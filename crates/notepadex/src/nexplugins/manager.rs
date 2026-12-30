//! Plugins > NotepadEX Plugins: the installed plugins, what each may do,
//! their settings and logs.

use super::{store, Plugin};
use crate::app::App;
use egui::{RichText, Ui};
use nex_plugin_api::manifest::{Permission, Setting};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const GUIDE: &str = "https://github.com/iairu/notepadex/blob/main/docs/PLUGIN_SDK.md";

#[derive(Default)]
pub struct Manager {
    pub open: bool,
    message: Option<(String, bool)>,
    /// The permissions checked in the question about a plugin.
    choice: HashMap<String, HashSet<Permission>>,
    /// Texts of settings being typed.
    typing: HashMap<(String, String), String>,
    #[cfg(target_arch = "wasm32")]
    picked: std::rc::Rc<std::cell::RefCell<Option<Vec<u8>>>>,
}

impl Manager {
    pub fn say(&mut self, text: impl Into<String>, error: bool) {
        self.message = Some((text.into(), error));
    }
}

/// What was clicked, done once the window is drawn.
enum Do {
    On(String, Vec<Permission>),
    Off(String),
    Remove(String),
    Grant(String, Permission, bool),
    Setting(String, String, Value),
    Install,
    Sample,
    Reload,
    Guide,
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    #[cfg(target_arch = "wasm32")]
    {
        let picked = app.nexplugins.manager.picked.borrow_mut().take();
        if let Some(wasm) = picked {
            installed(app, ctx, &wasm, None);
        }
    }
    if !app.nexplugins.manager.open {
        return;
    }
    let mut open = true;
    let mut todo = Vec::new();
    let mut manager = std::mem::take(&mut app.nexplugins.manager);
    crate::os_window::simple(
        ctx,
        "nexplugins-manager",
        "NotepadEX Plugins",
        560.0,
        &mut open,
        |ui| window(app, &mut manager, ui, &mut todo),
    );
    manager.open = open;
    app.nexplugins.manager = manager;
    for t in todo {
        act(app, ctx, t);
    }
}

fn window(app: &App, m: &mut Manager, ui: &mut Ui, todo: &mut Vec<Do>) {
    let all = &app.nexplugins;
    egui::ScrollArea::vertical()
        .id_salt("nexplugins_list")
        .max_height(420.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if all.list.is_empty() && all.broken.is_empty() {
                ui.label(
                    "No plugins are installed. A NotepadEX plugin is one .wasm file. \
                     It runs in a sandbox and can only do what you allow.",
                );
                ui.add_space(4.0);
            }
            for p in &all.list {
                ui.push_id(p.id(), |ui| plugin(app, m, ui, p, todo));
                ui.separator();
            }
            for (id, why) in &all.broken {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(id).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Remove").clicked() {
                            todo.push(Do::Remove(id.clone()));
                        }
                    });
                });
                ui.colored_label(app.theme.error, why);
                ui.separator();
            }
        });
    if let Some((text, error)) = &m.message {
        let c = if *error {
            app.theme.error
        } else {
            ui.visuals().text_color()
        };
        ui.colored_label(c, text);
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if ui.button("Install Plugin...").clicked() {
            todo.push(Do::Install);
        }
        if all.position(super::SAMPLE_ID).is_none()
            && ui
                .button("Install the Sample")
                .on_hover_text("TODO Lens: highlights TODO and FIXME, and lists them in a panel")
                .clicked()
        {
            todo.push(Do::Sample);
        }
        if !crate::platform::IS_WEB
            && ui
                .add_enabled(!all.list.is_empty(), egui::Button::new("Reload"))
                .on_hover_text(
                    "Reads the plugins again from the files they were installed from, \
                     for plugins you are working on",
                )
                .clicked()
        {
            todo.push(Do::Reload);
        }
        if ui.button("Write a Plugin...").clicked() {
            todo.push(Do::Guide);
        }
    });
}

fn plugin(app: &App, m: &mut Manager, ui: &mut Ui, p: &Plugin, todo: &mut Vec<Do>) {
    let id = p.id();
    let asks = p.needs_consent();
    ui.horizontal(|ui| {
        ui.label(RichText::new(&p.manifest.name).strong());
        ui.label(RichText::new(&p.manifest.version).weak());
        if !p.active() && !asks {
            ui.label(RichText::new("off").weak());
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Remove").clicked() {
                todo.push(Do::Remove(id.into()));
            }
            if p.active() {
                if ui.button("Turn Off").clicked() {
                    todo.push(Do::Off(id.into()));
                }
            } else if !asks && ui.button("Turn On").clicked() {
                todo.push(Do::On(id.into(), p.entry.granted.clone()));
            }
        });
    });
    if !p.manifest.authors.is_empty() {
        ui.label(RichText::new(p.manifest.authors.join(", ")).small().weak());
    }
    if !p.manifest.description.is_empty() {
        ui.label(&p.manifest.description);
    }
    if let Some(h) = &p.manifest.homepage {
        ui.hyperlink_to(RichText::new(h).small(), h);
    }
    if asks {
        question(m, ui, p, todo);
        return;
    }
    if let Some(why) = &p.failed {
        ui.colored_label(app.theme.error, crate::said!("Stopped. {why}"));
    }
    if !p.manifest.permissions.is_empty() {
        ui.collapsing("Permissions", |ui| {
            for n in &p.manifest.permissions {
                let mut on = p.entry.granted.contains(n);
                if ui
                    .checkbox(&mut on, n.describe())
                    .on_hover_text(n.to_string())
                    .changed()
                {
                    todo.push(Do::Grant(id.into(), n.clone(), on));
                }
            }
        });
    }
    if !p.manifest.settings.is_empty() {
        ui.collapsing("Settings", |ui| {
            for s in &p.manifest.settings {
                setting(m, ui, p, s, todo);
            }
        });
    }
    if !p.log.is_empty() {
        ui.collapsing("Log", |ui| {
            egui::ScrollArea::vertical()
                .id_salt("log")
                .max_height(120.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &p.log {
                        ui.label(RichText::new(line).small().monospace());
                    }
                });
        });
    }
}

/// What the plugin asks for, before it runs the first time and when an
/// update asks for more.
fn question(m: &mut Manager, ui: &mut Ui, p: &Plugin, todo: &mut Vec<Do>) {
    let update = !p.entry.asked.is_empty();
    let choice = m.choice.entry(p.id().into()).or_insert_with(|| {
        // what the user refused before stays refused
        let refused = |n: &&Permission| !p.entry.asked.contains(n) || p.entry.granted.contains(n);
        let all = p.manifest.permissions.iter();
        all.filter(refused).cloned().collect()
    });
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(if update {
            "This version asks for more. Allow it to:"
        } else {
            "Allow this plugin to:"
        });
        for n in &p.manifest.permissions {
            let mut on = choice.contains(n);
            let new = update && !p.entry.asked.contains(n);
            let text = if new {
                format!("{} (new)", n.describe())
            } else {
                n.describe()
            };
            if ui
                .checkbox(&mut on, text)
                .on_hover_text(n.to_string())
                .changed()
            {
                if on {
                    choice.insert(n.clone());
                } else {
                    choice.remove(n);
                }
            }
        }
        ui.label(
            RichText::new(
                "Apart from its own commands and panels it can do nothing else: \
                 it has no access to other files, programs or servers.",
            )
            .small()
            .weak(),
        );
        if ui.button("Allow and Turn On").clicked() {
            let given = p.manifest.permissions.iter();
            let given = given.filter(|n| choice.contains(n)).cloned().collect();
            todo.push(Do::On(p.id().into(), given));
        }
    });
}

fn setting(m: &mut Manager, ui: &mut Ui, p: &Plugin, s: &Setting, todo: &mut Vec<Do>) {
    let Some(value) = p.setting(&s.key) else {
        return;
    };
    let mut set = |v: Value| todo.push(Do::Setting(p.id().into(), s.key.clone(), v));
    match &value {
        Value::Bool(on) => {
            let mut on = *on;
            if ui.checkbox(&mut on, &s.title).changed() {
                set(on.into());
            }
        }
        Value::String(now) if !s.choices.is_empty() => {
            ui.horizontal(|ui| {
                ui.label(&s.title);
                egui::ComboBox::from_id_salt(&s.key)
                    .selected_text(now)
                    .show_ui(ui, |ui| {
                        for c in &s.choices {
                            if ui.selectable_label(c == now, c).clicked() {
                                set(c.clone().into());
                            }
                        }
                    });
            });
        }
        Value::Number(n) => {
            ui.horizontal(|ui| {
                ui.label(&s.title);
                let whole = !s.default.is_f64();
                let mut x = n.as_f64().unwrap_or(0.0);
                let r = ui.add(
                    egui::DragValue::new(&mut x)
                        .range(s.min.unwrap_or(f64::MIN)..=s.max.unwrap_or(f64::MAX))
                        .max_decimals(if whole { 0 } else { 3 }),
                );
                if r.changed() {
                    set(if whole {
                        (x.round() as i64).into()
                    } else {
                        x.into()
                    });
                }
            });
        }
        Value::String(now) => {
            ui.horizontal(|ui| {
                ui.label(&s.title);
                let key = (p.id().to_string(), s.key.clone());
                let mut text = m.typing.get(&key).unwrap_or(now).clone();
                let r = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .desired_width(crate::narrow::field(ui.ctx(), 280.0)),
                );
                if r.changed() {
                    m.typing.insert(key.clone(), text.clone());
                }
                if r.lost_focus() {
                    m.typing.remove(&key);
                    if text != *now {
                        set(text.into());
                    }
                }
            });
        }
        _ => {}
    }
    if !s.description.is_empty() {
        ui.label(RichText::new(&s.description).small().weak());
    }
}

fn act(app: &mut App, ctx: &egui::Context, what: Do) {
    let at = |app: &App, id: &str| app.nexplugins.position(id);
    match what {
        Do::On(id, granted) => {
            app.nexplugins.manager.choice.remove(&id);
            if let Some(i) = at(app, &id) {
                super::set_enabled(app, ctx, i, Some(granted));
            }
        }
        Do::Off(id) => {
            if let Some(i) = at(app, &id) {
                super::set_enabled(app, ctx, i, None);
            }
        }
        Do::Remove(id) => {
            app.nexplugins.manager.choice.remove(&id);
            super::remove(app, &id);
        }
        Do::Grant(id, n, on) => {
            if let Some(i) = at(app, &id) {
                let granted = &mut app.nexplugins.list[i].entry.granted;
                granted.retain(|g| *g != n);
                if on {
                    granted.push(n);
                }
                app.nexplugins.save();
            }
        }
        Do::Setting(id, key, value) => {
            if let Some(i) = at(app, &id) {
                super::change_setting(app, ctx, i, &key, value);
            }
        }
        Do::Install => pick(app, ctx),
        Do::Sample => installed(app, ctx, super::sample_wasm(), None),
        Do::Reload => reload(app, ctx),
        Do::Guide => {
            if let Err(e) = crate::platform::open_url(ctx, GUIDE) {
                app.nexplugins.manager.say(format!("{GUIDE}: {e}"), true);
            }
        }
    }
}

fn installed(app: &mut App, ctx: &egui::Context, wasm: &[u8], source: Option<String>) {
    match super::install(app, ctx, wasm, source) {
        Ok(name) => app
            .nexplugins
            .manager
            .say(crate::said!("{name} is installed."), false),
        Err(e) => app.nexplugins.manager.say(e, true),
    }
    app.nexplugins.manager.open = true;
}

#[cfg(not(target_arch = "wasm32"))]
fn pick(app: &mut App, ctx: &egui::Context) {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Install Plugin")
        .add_filter("NotepadEX plugin", &["wasm"])
        .pick_file()
    else {
        return;
    };
    match std::fs::read(&path) {
        Ok(wasm) => installed(app, ctx, &wasm, Some(path.to_string_lossy().into_owned())),
        Err(e) => app
            .nexplugins
            .manager
            .say(format!("{}: {e}", path.display()), true),
    }
}

#[cfg(target_arch = "wasm32")]
fn pick(app: &mut App, ctx: &egui::Context) {
    let (picked, ctx) = (app.nexplugins.manager.picked.clone(), ctx.clone());
    crate::platform::pick_plugin(move |_name, wasm| {
        *picked.borrow_mut() = Some(wasm);
        ctx.request_repaint();
    });
}

/// Installs every plugin again whose file has changed, and starts the
/// others anew.
fn reload(app: &mut App, ctx: &egui::Context) {
    let all: Vec<(String, Option<String>)> = app
        .nexplugins
        .list
        .iter()
        .map(|p| (p.id().to_string(), p.entry.source.clone()))
        .collect();
    for (id, source) in all {
        let file = source
            .as_ref()
            .and_then(|s| std::fs::read(s).ok())
            .filter(|w| nex_plugin_api::manifest::read(w).is_ok_and(|m| m.id == id));
        let (wasm, source) = match file {
            Some(w) => (Some(w), source),
            None => (store::read(&format!("{id}.wasm")), source),
        };
        if let Some(Err(e)) = wasm.map(|w| super::install(app, ctx, &w, source)) {
            app.nexplugins.manager.say(e, true);
            return;
        }
    }
    app.nexplugins
        .manager
        .say("The plugins were reloaded.", false);
}
