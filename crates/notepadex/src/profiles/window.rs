//! Settings > Profiles > Manage Profiles...: the profiles on the left, the
//! one picked on the right.

use super::{active, bundle, Part, Profile, Start, TEMPLATES};
use crate::app::App;
use egui::{RichText, Ui};
use std::collections::BTreeSet;
use std::path::PathBuf;

const COLOURS: [(&str, u32); 8] = [
    ("Blue", 0x3B82C4),
    ("Teal", 0x2A9D8F),
    ("Green", 0x4F9D69),
    ("Yellow", 0xC9A227),
    ("Orange", 0xD9822B),
    ("Red", 0xC8553D),
    ("Pink", 0xC45B93),
    ("Purple", 0x7B61C4),
];

pub struct State {
    /// The id of the profile shown.
    selected: String,
    /// Its name while it is typed.
    name: String,
    view: View,
    error: Option<String>,
}

enum View {
    Details { confirm_delete: bool },
    New(New),
    Export(BTreeSet<Part>),
}

struct New {
    name: String,
    colour: Option<u32>,
    start: Start,
    shared: BTreeSet<Part>,
    focus: bool,
}

impl State {
    fn on(app: &App, id: &str) -> State {
        State {
            selected: id.to_string(),
            name: app
                .profiles
                .list
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.name.clone())
                .unwrap_or_default(),
            view: View::Details {
                confirm_delete: false,
            },
            error: None,
        }
    }
}

/// Opens the window on a profile (None: the one in use).
pub fn open(app: &mut App, id: Option<&str>) {
    app.profiles.refresh();
    let id = id.map_or_else(|| active().id.clone(), str::to_string);
    app.profiles.window = Some(State::on(app, &id));
}

pub fn open_new(app: &mut App) {
    open(app, None);
    let start = Start::Copy(active().id.clone());
    if let Some(w) = &mut app.profiles.window {
        w.view = View::New(New::from(start));
    }
}

pub fn open_export(app: &mut App, id: &str) {
    open(app, Some(id));
    if let Some(w) = &mut app.profiles.window {
        w.view = View::Export(Part::ALL.into());
    }
}

impl New {
    fn from(start: Start) -> New {
        New {
            name: String::new(),
            colour: Some(COLOURS[0].1),
            start,
            shared: BTreeSet::new(),
            focus: true,
        }
    }
}

/// What a click asks for, done once the window is drawn.
enum Ask {
    Select(String),
    ShowNew(Start),
    ShowExport,
    Back,
    Create,
    Switch,
    Delete,
    Export,
    Change(Profile),
    Tie(PathBuf, Option<String>),
    PickFolder,
    Run(i32),
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut w) = app.profiles.window.take() else {
        return;
    };
    // deleted meanwhile
    if !app.profiles.list.iter().any(|p| p.id == w.selected) {
        w = State::on(app, "");
    }
    let mut open = true;
    let mut ask = None;
    let width = 660.0_f32.min(ctx.content_rect().width() - 40.0);
    crate::os_window::simple(ctx, "profiles", super::TITLE, width, &mut open, |ui| {
        let phone = crate::narrow::phone(ui.ctx());
        crate::narrow::beside(ui, |ui| {
            let side = if phone {
                ui.available_width()
            } else {
                (width * 0.3).max(130.0)
            };
            ui.vertical(|ui| {
                ui.set_width(side);
                side_list(app, ui, &w, &mut ask);
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.set_width(if phone { side } else { width - side - 24.0 });
                match &mut w.view {
                    View::New(_) => new_form(app, ui, &mut w, &mut ask),
                    View::Export(_) => export_form(app, ui, &mut w, &mut ask),
                    View::Details { .. } => details(app, ui, &mut w, &mut ask),
                }
                if let Some(e) = &w.error {
                    ui.add_space(4.0);
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
            });
        });
    });
    if !open {
        return;
    }
    if let Some(ask) = ask {
        w.error = None;
        if !answer(app, ctx, &mut w, ask) {
            return;
        }
    }
    // a command may have opened the window anew
    if app.profiles.window.is_none() {
        app.profiles.window = Some(w);
    }
}

/// Does what was asked; false closes the window.
fn answer(app: &mut App, ctx: &egui::Context, w: &mut State, ask: Ask) -> bool {
    match ask {
        Ask::Select(id) => *w = State::on(app, &id),
        Ask::ShowNew(start) => w.view = View::New(New::from(start)),
        Ask::ShowExport => w.view = View::Export(Part::ALL.into()),
        Ask::Back => *w = State::on(app, &w.selected.clone()),
        Ask::Create => {
            let View::New(n) = &w.view else { return true };
            let made = {
                // what was changed a moment ago is part of a copy
                crate::config::Config::flush(app, ctx.input(|i| i.time));
                super::create(&n.name, n.colour, n.shared.clone(), &n.start)
            };
            match made {
                Ok(p) => {
                    super::switch(app, ctx, &p.id);
                    *w = State::on(app, &p.id);
                }
                Err(e) => w.error = Some(format!("The profile was not made: {e}")),
            }
        }
        Ask::Switch => super::switch(app, ctx, &w.selected.clone()),
        Ask::Delete => {
            super::discard(app, ctx, &w.selected.clone());
            *w = State::on(app, "");
        }
        Ask::Export => {
            let View::Export(parts) = &w.view else {
                return true;
            };
            let Some(p) = super::get(&w.selected) else {
                return true;
            };
            crate::config::Config::flush(app, ctx.input(|i| i.time));
            let b = bundle::Bundle::of(app, &p, parts);
            match save_export(&b) {
                Ok(Some(place)) => {
                    app.notify(ctx, crate::said!("{} exported to {place}", p.name));
                    *w = State::on(app, &p.id);
                }
                Ok(None) => {}
                Err(e) => w.error = Some(format!("The profile was not exported: {e}")),
            }
        }
        Ask::Change(p) => {
            if let Err(e) = super::change(app, ctx, p) {
                w.error = Some(e.to_string());
            }
        }
        Ask::Tie(dir, id) => super::tie_folder(app, ctx, &dir, id.as_deref()),
        Ask::PickFolder => {
            if let Some(dir) = crate::platform::pick_folder() {
                super::tie_folder(app, ctx, &dir, Some(&w.selected.clone()));
            }
        }
        Ask::Run(id) => {
            super::run(app, ctx, id);
            return false;
        }
    }
    true
}

/// Where the file went; None when the dialog was cancelled.
fn save_export(b: &bundle::Bundle) -> std::io::Result<Option<String>> {
    let name: String = b
        .name
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let file = format!("{name}.{}", bundle::EXTENSION);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export Profile")
            .set_file_name(&file)
            .add_filter("NotepadEX profile", &[bundle::EXTENSION])
            .save_file()
        else {
            return Ok(None);
        };
        nex_core::safe_write::write(&path, b.to_text())?;
        Ok(Some(path.display().to_string()))
    }
    #[cfg(target_arch = "wasm32")]
    {
        crate::platform::download(&file, b.to_text().as_bytes());
        Ok(Some(file))
    }
}

fn side_list(app: &App, ui: &mut Ui, w: &State, ask: &mut Option<Ask>) {
    let current = active();
    let making = matches!(w.view, View::New(_));
    egui::ScrollArea::vertical()
        .id_salt("profiles-list")
        .max_height(330.0)
        .show(ui, |ui| {
            for p in &app.profiles.list {
                let mut text = RichText::new(format!("      {}", p.name));
                if p.id == current.id {
                    text = text.strong();
                }
                let selected = !making && p.id == w.selected;
                let resp = ui.add_sized(
                    [ui.available_width(), 22.0],
                    egui::Button::selectable(selected, text)
                        .truncate()
                        .right_text(if p.id == current.id { "✔" } else { "" }),
                );
                super::dot(
                    ui,
                    resp.rect.left_center() + egui::vec2(12.0, 0.0),
                    p.colour,
                );
                if resp.clicked() {
                    *ask = Some(Ask::Select(p.id.clone()));
                }
                if resp.double_clicked() {
                    *ask = Some(Ask::Switch);
                }
            }
        });
    ui.separator();
    if ui.button("New Profile...").clicked() {
        *ask = Some(Ask::ShowNew(Start::Copy(current.id.clone())));
    }
    ui.menu_button("Import...", |ui| {
        for (id, title) in [
            (super::CMD_IMPORT, "From a Profile File..."),
            (super::CMD_IMPORT_VSCODE, "From VS Code..."),
            (super::CMD_IMPORT_NPP, "From Notepad++..."),
        ] {
            if ui.button(title).clicked() {
                *ask = Some(Ask::Run(id));
                ui.close();
            }
        }
    });
}

/// The colours a profile's dot can have; true when one was picked.
fn swatches(ui: &mut Ui, colour: &mut Option<u32>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("Colour:");
        ui.spacing_mut().item_spacing.x = 2.0;
        let all = std::iter::once(("None", None)).chain(COLOURS.map(|(n, c)| (n, Some(c))));
        for (name, c) in all {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
            crate::a11y::button(&resp, name);
            if *colour == c {
                let ink = ui.visuals().text_color();
                ui.painter()
                    .circle_stroke(rect.center(), 8.0, egui::Stroke::new(1.5, ink));
            }
            match c {
                Some(c) => {
                    ui.painter()
                        .circle_filled(rect.center(), 5.5, super::colour32(c));
                }
                None => super::dot(ui, rect.center(), None),
            }
            if resp.on_hover_text(name).clicked() {
                *colour = c;
                changed = true;
            }
        }
    });
    changed
}

/// A check box for each part: checked when the profile has its own. True
/// when one was clicked.
fn part_boxes(ui: &mut Ui, shared: &mut BTreeSet<Part>) -> bool {
    let mut changed = false;
    for part in Part::ALL {
        let mut own = !shared.contains(&part);
        ui.horizontal(|ui| {
            if ui
                .checkbox(&mut own, part.label())
                .on_hover_text(part.hover())
                .changed()
            {
                changed = true;
                if own {
                    shared.remove(&part);
                } else {
                    shared.insert(part);
                }
            }
            if !own {
                ui.weak("as in Default");
            }
        });
    }
    changed
}

fn details(app: &App, ui: &mut Ui, w: &mut State, ask: &mut Option<Ask>) {
    let Some(p) = app.profiles.list.iter().find(|p| p.id == w.selected) else {
        return;
    };
    let in_use = active().id == p.id;
    if p.is_default() {
        ui.heading(&p.name);
        ui.label(
            "The settings NotepadEX has always had. Other profiles can take any part of \
             theirs from here.",
        );
    } else {
        ui.horizontal(|ui| {
            let label = ui.label("Name:").id;
            let field = ui
                .add(
                    egui::TextEdit::singleline(&mut w.name)
                        .desired_width(crate::narrow::field(ui.ctx(), 240.0)),
                )
                .labelled_by(label);
            if field.lost_focus() && w.name.trim() != p.name {
                match super::name_problem(&app.profiles.list, &p.id, &w.name) {
                    Some(problem) => {
                        w.error = Some(problem.into());
                        w.name = p.name.clone();
                    }
                    None => {
                        w.error = None;
                        *ask = Some(Ask::Change(Profile {
                            name: super::clean_name(&w.name),
                            ..p.clone()
                        }));
                    }
                }
            }
        });
        let mut colour = p.colour;
        if swatches(ui, &mut colour) {
            *ask = Some(Ask::Change(Profile {
                colour,
                ..p.clone()
            }));
        }
        ui.add_space(6.0);
        ui.strong("What this profile has of its own");
        let mut shared = p.shared.clone();
        if part_boxes(ui, &mut shared) {
            *ask = Some(Ask::Change(Profile {
                shared,
                ..p.clone()
            }));
        }
    }
    if !crate::platform::IS_WEB {
        ui.add_space(6.0);
        folders(app, ui, p, ask);
    }
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        let text = if in_use { "In Use" } else { "Switch to It" };
        if ui.add_enabled(!in_use, egui::Button::new(text)).clicked() {
            *ask = Some(Ask::Switch);
        }
        if ui.button("Duplicate...").clicked() {
            *ask = Some(Ask::ShowNew(Start::Copy(p.id.clone())));
        }
        if ui.button("Export...").clicked() {
            *ask = Some(Ask::ShowExport);
        }
        if !p.is_default() && ui.button("Delete...").clicked() {
            w.view = View::Details {
                confirm_delete: true,
            };
        }
    });
    if let View::Details {
        confirm_delete: true,
    } = w.view
    {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Delete {} and its settings?", p.name));
            if ui.button("Delete").clicked() {
                *ask = Some(Ask::Delete);
            }
            if ui.button("Keep").clicked() {
                w.view = View::Details {
                    confirm_delete: false,
                };
            }
        });
    }
}

/// The folders a profile opens with.
fn folders(app: &App, ui: &mut Ui, p: &Profile, ask: &mut Option<Ask>) {
    ui.strong("Folders that open with this profile");
    let tied = &app.profiles.local.folders;
    let mut any = false;
    egui::ScrollArea::vertical()
        .id_salt("profiles-folders")
        .max_height(100.0)
        .show(ui, |ui| {
            for dir in tied.iter().filter(|(_, id)| **id == p.id).map(|(d, _)| d) {
                any = true;
                ui.horizontal(|ui| {
                    let remove = ui.small_button("✖").on_hover_text("Remove");
                    crate::a11y::rename(&remove, &crate::said!("Remove {}", dir.display()));
                    if remove.clicked() {
                        *ask = Some(Ask::Tie(dir.clone(), None));
                    }
                    ui.add(egui::Label::new(dir.display().to_string()).truncate());
                });
            }
        });
    if !any {
        ui.weak("None. A folder in a tied folder opens with its profile too.");
    }
    ui.horizontal(|ui| {
        let open = app.panels.folders.first();
        let open = open.filter(|f| tied.get(*f) != Some(&p.id));
        if let Some(dir) = open {
            if ui
                .button("Add the Open Folder")
                .on_hover_text(dir.display().to_string())
                .clicked()
            {
                *ask = Some(Ask::Tie(dir.clone(), Some(p.id.clone())));
            }
        }
        if ui.button("Add Folder...").clicked() {
            *ask = Some(Ask::PickFolder);
        }
    });
}

fn new_form(app: &App, ui: &mut Ui, w: &mut State, ask: &mut Option<Ask>) {
    let View::New(n) = &mut w.view else { return };
    ui.heading("New Profile");
    let mut enter = false;
    ui.horizontal(|ui| {
        let label = ui.label("Name:").id;
        let field = ui
            .add(
                egui::TextEdit::singleline(&mut n.name)
                    .desired_width(crate::narrow::field(ui.ctx(), 240.0)),
            )
            .labelled_by(label);
        if std::mem::take(&mut n.focus) {
            field.request_focus();
        }
        enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    });
    swatches(ui, &mut n.colour);
    ui.add_space(6.0);
    ui.strong("Start with");
    for p in &app.profiles.list {
        let start = Start::Copy(p.id.clone());
        if p.id == active().id || n.start == start {
            let text = format!("The settings of {}", p.name);
            ui.radio_value(&mut n.start, start, text);
        }
    }
    ui.radio_value(&mut n.start, Start::Empty, "NotepadEX's own defaults");
    for (i, t) in TEMPLATES.iter().enumerate() {
        if ui
            .radio_value(&mut n.start, Start::Template(i), t.name)
            .on_hover_text(t.about)
            .clicked()
        {
            n.colour = Some(t.colour);
            if n.name.trim().is_empty() || TEMPLATES.iter().any(|t| t.name == n.name) {
                n.name = super::free_name(&app.profiles.list, t.name);
            }
        }
    }
    if let Start::Template(i) = n.start {
        ui.weak(TEMPLATES[i].about);
    }
    ui.add_space(6.0);
    ui.strong("What it has of its own");
    part_boxes(ui, &mut n.shared);
    ui.add_space(10.0);
    let problem = super::name_problem(&app.profiles.list, "", &n.name);
    ui.horizontal(|ui| {
        let create = ui
            .add_enabled(problem.is_none(), egui::Button::new("Create"))
            .on_disabled_hover_text(problem.unwrap_or_default());
        if create.clicked() || (enter && problem.is_none()) {
            *ask = Some(Ask::Create);
        }
        if ui.button("Cancel").clicked() {
            *ask = Some(Ask::Back);
        }
        if let Some(p) = problem.filter(|_| !n.name.trim().is_empty()) {
            ui.weak(p);
        }
    });
}

fn export_form(app: &App, ui: &mut Ui, w: &mut State, ask: &mut Option<Ask>) {
    let View::Export(parts) = &mut w.view else {
        return;
    };
    let name = app
        .profiles
        .list
        .iter()
        .find(|p| p.id == w.selected)
        .map_or("", |p| p.name.as_str());
    ui.heading(crate::said!("Export {name}"));
    ui.label(
        "One file with the settings of this profile, to import on another computer or give \
         to someone.",
    );
    ui.add_space(6.0);
    for part in Part::ALL {
        let mut on = parts.contains(&part);
        if ui
            .checkbox(&mut on, part.label())
            .on_hover_text(part.hover())
            .changed()
        {
            if on {
                parts.insert(part);
            } else {
                parts.remove(&part);
            }
        }
    }
    ui.add_space(4.0);
    ui.weak(
        "Left out: tokens and accounts, the open folders, and settings that name a folder \
         on this computer. Macros and Run commands are part of the shortcuts.",
    );
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!parts.is_empty(), egui::Button::new("Export..."))
            .clicked()
        {
            *ask = Some(Ask::Export);
        }
        if ui.button("Cancel").clicked() {
            *ask = Some(Ask::Back);
        }
    });
}
