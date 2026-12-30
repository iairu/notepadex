//! NotepadEX's own plugins: sandboxed WebAssembly that adds commands, menu
//! entries, panels, editor decorations and settings, on the desktop and in
//! the web app (docs/PLUGIN_SDK.md).
//!
//! Three kinds of add-ons live side by side: Notepad++'s plugin DLLs
//! (crate::npp, Windows only), zedex extensions (crate::extensions) and
//! these. A plugin is one `.wasm` file with its `plugin.toml` inside.
//!
//! * [`store`]: the installed plugins and what the user chose for them;
//! * [`runtime`]: a running plugin;
//! * [`host`]: what a plugin may ask for, and the permissions;
//! * [`panel`]: draws the plugins' panels and decorations;
//! * [`manager`]: Plugins > NotepadEX Plugins.

mod host;
mod manager;
mod panel;
mod runtime;
mod store;

pub use panel::{decorate, panel_ui};

use crate::app::App;
use crate::panels::Panel;
use crate::scroll_menu::UiExt as _;
use nex_plugin_api::manifest::{self, Manifest, Permission};
use nex_plugin_api::{ui::Node, DocumentInfo, Event, EventKind, API_VERSION};
use runtime::{Runtime, Step};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use store::Entry;

/// Plugins > NotepadEX Plugins...
pub const CMD_MANAGER: i32 = 990_000;
/// The commands of the plugins, by a hash of their names.
const CMD_FIRST: i32 = 990_100;
const CMD_LAST: i32 = 997_999;
/// The panels of the plugins, as [`Panel::Plugin`] numbers them.
const CMD_PANEL_FIRST: i32 = 998_000;
const CMD_PANEL_LAST: i32 = 999_999;

pub const MANAGER_TITLE: &str = "NotepadEX Plugins...";

/// The plugin that comes with NotepadEX, to try and to learn from.
/// Not inlined, so that the web app loads it later (docs/WEB_PARTS.md).
#[inline(never)]
fn sample_wasm() -> &'static [u8] {
    include_bytes!("../../../../plugins/todo-lens/todo-lens.wasm")
}
const SAMPLE_ID: &str = "todo-lens";

/// The lines kept of a plugin's log.
const LOG_LINES: usize = 200;
/// The events that wait for a plugin that is busy.
const MAX_WAITING: usize = 500;

pub fn handles(id: i32) -> bool {
    (CMD_MANAGER..=CMD_PANEL_LAST).contains(&id)
}

// ----- panels: known to crate::panels by number -----------------------------

/// A panel of a plugin. [`Panel`] is `Copy` and names itself without the
/// App, so these stay for as long as NotepadEX runs.
pub struct PanelDef {
    pub key: String,
    pub title: String,
    pub place: manifest::Place,
    plugin: String,
    panel: String,
}

static PANELS: Mutex<Vec<&'static PanelDef>> = Mutex::new(Vec::new());

/// The panel of number `n` of [`Panel::Plugin`].
pub fn panel_def(n: u16) -> Option<&'static PanelDef> {
    PANELS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(usize::from(n))
        .copied()
}

pub fn panel_command(n: u16) -> i32 {
    CMD_PANEL_FIRST + i32::from(n)
}

pub fn panel_of_command(id: i32) -> Option<Panel> {
    let n = u16::try_from(id.checked_sub(CMD_PANEL_FIRST)?).ok()?;
    panel_def(n).map(|_| Panel::Plugin(n))
}

/// The panel with a [`PanelDef::key`].
pub fn panel_of_key(key: &str) -> Option<Panel> {
    let all = PANELS.lock().unwrap_or_else(|e| e.into_inner());
    let n = all.iter().rposition(|d| d.key == key)?;
    Some(Panel::Plugin(n as u16))
}

/// Whether the panel's plugin is on.
pub fn has_panel(app: &App, panel: Panel) -> bool {
    plugin_panel(app, panel).is_some()
}

/// The number of a plugin's panel: the same again when it is loaded again.
fn intern_panel(plugin: &str, p: &manifest::PanelDef) -> Option<Panel> {
    let mut all = PANELS.lock().unwrap_or_else(|e| e.into_inner());
    let known = all.iter().position(|d| {
        d.plugin == plugin && d.panel == p.id && d.title == p.title && d.place == p.place
    });
    let n = known.unwrap_or(all.len());
    if CMD_PANEL_FIRST + n as i32 > CMD_PANEL_LAST {
        return None;
    }
    if known.is_none() {
        all.push(Box::leak(Box::new(PanelDef {
            key: format!("plugin.{plugin}.{}", p.id),
            title: p.title.clone(),
            place: p.place,
            plugin: plugin.into(),
            panel: p.id.clone(),
        })));
    }
    Some(Panel::Plugin(n as u16))
}

// ----- the installed plugins ------------------------------------------------

struct CommandState {
    /// Its number, for menus and shortcuts.
    cmd: i32,
    enabled: bool,
    checked: bool,
}

struct PanelState {
    panel: Panel,
    /// It was on screen in the last frame.
    visible: bool,
    /// What the plugin put in it.
    content: Option<Arc<Node>>,
}

/// An event that waits for the plugin, or that it is dealing with.
struct Queued {
    event: Event,
    /// The user asked for it: the plugin may show a message box.
    user: bool,
}

struct Plugin {
    manifest: Manifest,
    entry: Entry,
    run: Option<Runtime>,
    /// The module was compiled and started.
    ready: bool,
    waiting: VecDeque<Queued>,
    /// The plugin is dealing with an event, and whether it is the user's.
    working: Option<bool>,
    /// Why it stopped.
    failed: Option<String>,
    log: VecDeque<String>,
    commands: Vec<CommandState>,
    panels: Vec<PanelState>,
    /// Timers: id and when they are due.
    timers: Vec<(String, f64)>,
    requests: Vec<host::Request>,
    /// What it stored, once read.
    stored: Option<Map<String, Value>>,
    stored_changed: bool,
    /// Texts being typed into the panels' fields, by panel and id.
    typing: HashMap<(String, String), String>,
}

impl Plugin {
    fn new(manifest: Manifest, entry: Entry) -> Plugin {
        Plugin {
            manifest,
            entry,
            run: None,
            ready: false,
            waiting: VecDeque::new(),
            working: None,
            failed: None,
            log: VecDeque::new(),
            commands: Vec::new(),
            panels: Vec::new(),
            timers: Vec::new(),
            requests: Vec::new(),
            stored: None,
            stored_changed: false,
            typing: HashMap::new(),
        }
    }

    fn id(&self) -> &str {
        &self.manifest.id
    }

    /// It asks for something the user was not asked about yet: new, or
    /// updated.
    fn needs_consent(&self) -> bool {
        self.manifest
            .permissions
            .iter()
            .any(|p| !self.entry.asked.contains(p))
    }

    /// Turned on, with every permission decided.
    fn active(&self) -> bool {
        self.entry.enabled && !self.needs_consent()
    }

    /// Whether the user allowed `p`, and the plugin asked for it.
    fn may(&self, p: &Permission) -> bool {
        self.entry.granted.contains(p) && self.manifest.permissions.contains(p)
    }

    fn setting(&self, key: &str) -> Option<Value> {
        let def = self.manifest.settings.iter().find(|s| s.key == key)?;
        let kept = self.entry.settings.get(key).filter(|v| def.accepts(v));
        Some(kept.unwrap_or(&def.default).clone())
    }

    fn write_log(&mut self, text: &str) {
        for line in text.lines() {
            if self.log.len() >= LOG_LINES {
                self.log.pop_front();
            }
            self.log.push_back(line.chars().take(1000).collect());
        }
    }

    /// Queues an event. Of several changes of a document that wait, the
    /// last is told.
    fn queue(&mut self, event: Event, user: bool) {
        let same = |a: &Event, b: &Event| match (a, b) {
            (Event::DocumentChanged { document: a }, Event::DocumentChanged { document: b })
            | (Event::SelectionChanged { document: a }, Event::SelectionChanged { document: b }) => {
                a.id == b.id
            }
            (Event::DocumentActivated { .. }, Event::DocumentActivated { .. }) => true,
            _ => false,
        };
        self.waiting.retain(|q| !same(&q.event, &event));
        if self.waiting.len() >= MAX_WAITING {
            self.waiting.pop_front();
        }
        self.waiting.push_back(Queued { event, user });
    }

    /// Ends the plugin's run and forgets what belonged to it.
    fn halt(&mut self) {
        self.save_stored();
        self.run = None;
        self.ready = false;
        self.working = None;
        self.waiting.clear();
        self.timers.clear();
        for r in self.requests.drain(..) {
            r.cancel();
        }
        self.typing.clear();
        for p in &mut self.panels {
            p.content = None;
            p.visible = false;
        }
        for c in &mut self.commands {
            c.enabled = true;
            c.checked = false;
        }
    }

    fn save_stored(&mut self) {
        if !std::mem::take(&mut self.stored_changed) {
            return;
        }
        let map = self.stored.clone().unwrap_or_default();
        let name = format!("{}.json", self.id());
        if let Err(e) = store::write(&name, Value::Object(map).to_string().as_bytes()) {
            self.write_log(&format!("What it stored was not saved: {e}"));
        }
    }
}

/// The state of the documents when the plugins last heard of them.
#[derive(Default)]
struct Seen {
    documents: BTreeMap<u64, SeenDocument>,
    active: u64,
    selection: (u64, usize, usize),
}

struct SeenDocument {
    revision: u64,
    dirty: bool,
}

#[derive(Default)]
pub struct NexPlugins {
    loaded: bool,
    list: Vec<Plugin>,
    /// Plugins that could not be read, by id, and why.
    broken: BTreeMap<String, String>,
    /// "plugin/command" of each number that was given.
    commands: HashMap<i32, String>,
    seen: Seen,
    decorations: panel::Decorations,
    next_request: u64,
    manager: manager::Manager,
}

impl NexPlugins {
    fn position(&self, id: &str) -> Option<usize> {
        self.list.iter().position(|p| p.id() == id)
    }

    /// The number of a command: a hash of its name, so that a macro that
    /// uses it finds it again.
    fn command_number(&mut self, plugin: &str, command: &str) -> Option<i32> {
        const IDS: u32 = (CMD_LAST - CMD_FIRST + 1) as u32;
        let name = format!("{plugin}/{command}");
        let hash = name.bytes().fold(0x811c_9dc5u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
        });
        // the next free one when two names meet
        let cmd = (0..IDS)
            .map(|n| CMD_FIRST + ((hash % IDS + n) % IDS) as i32)
            .find(|cmd| self.commands.get(cmd).is_none_or(|n| *n == name))?;
        self.commands.insert(cmd, name);
        Some(cmd)
    }

    /// The plugin and command of number `cmd`, while the plugin is on.
    fn command_of(&self, cmd: i32) -> Option<(usize, usize)> {
        self.list.iter().enumerate().find_map(|(i, p)| {
            let c = p.commands.iter().position(|c| c.cmd == cmd)?;
            p.active().then_some((i, c))
        })
    }

    fn save(&mut self) {
        let entries = self.list.iter().map(|p| (p.id(), &p.entry));
        if let Err(e) = store::save(entries) {
            self.manager
                .say(format!("plugins.json was not saved: {e}"), true);
        }
    }
}

/// `-noPlugin` and the setting for tests: none of the plugins is loaded.
fn switched_off() -> bool {
    crate::npp::DISABLED.load(std::sync::atomic::Ordering::Relaxed)
}

/// The first frame: reads the installed plugins and starts those that run
/// from the start.
fn load(app: &mut App, ctx: &egui::Context) {
    app.nexplugins.loaded = true;
    if switched_off() {
        return;
    }
    for (id, entry) in store::load() {
        let read = store::read(&format!("{id}.wasm"))
            .ok_or_else(|| "Its file is missing. Install it again.".to_string())
            .and_then(|wasm| manifest::read(&wasm))
            .and_then(|m| {
                if m.id == id {
                    Ok(m)
                } else {
                    Err(format!("The file is of another plugin, {}.", m.id))
                }
            });
        match read {
            Ok(m) => {
                app.nexplugins.list.push(Plugin::new(m, entry));
                let i = app.nexplugins.list.len() - 1;
                if app.nexplugins.list[i].active() {
                    turn_on(app, ctx, i);
                }
            }
            Err(e) => {
                app.nexplugins.broken.insert(id, e);
            }
        }
    }
}

/// Puts the commands and panels of plugin `i` into the app.
fn turn_on(app: &mut App, ctx: &egui::Context, i: usize) {
    let manifest = app.nexplugins.list[i].manifest.clone();
    let mut commands = Vec::new();
    for c in &manifest.commands {
        let Some(cmd) = app.nexplugins.command_number(&manifest.id, &c.id) else {
            continue;
        };
        commands.push(CommandState {
            cmd,
            enabled: true,
            checked: false,
        });
        // the key the user gave it, else its own when it is free
        let given = app.nexplugins.list[i].entry.keys.get(&c.id).cloned();
        let key = match &given {
            Some(k) => parse_key(k),
            None => c
                .key
                .as_deref()
                .and_then(parse_key)
                .filter(|k| !app.shortcuts.iter().any(|(s, _)| s == k)),
        };
        if key.is_some() {
            crate::shortcuts::set_key(app, cmd, key);
        }
    }
    let panels: Vec<PanelState> = manifest
        .panels
        .iter()
        .filter_map(|p| intern_panel(&manifest.id, p))
        .map(|panel| PanelState {
            panel,
            visible: false,
            content: None,
        })
        .collect();
    for (def, p) in manifest.panels.iter().zip(&panels) {
        // as the workspace had it, else as it was last
        let open = crate::workspace_panels::plugin_panel(app, &p.panel.key())
            .unwrap_or_else(|| app.nexplugins.list[i].entry.open.contains(&def.id));
        if open && !app.panels.is_open(p.panel) {
            app.panels.toggle(p.panel);
        }
    }
    let p = &mut app.nexplugins.list[i];
    p.commands = commands;
    p.panels = panels;
    p.failed = None;
    sync_palette(app);
    if manifest.starts_early() {
        start(app, ctx, i);
    }
}

/// Takes plugin `i` out of the app.
fn turn_off(app: &mut App, i: usize) {
    let p = &mut app.nexplugins.list[i];
    p.halt();
    p.failed = None;
    let id = p.id().to_string();
    let commands = std::mem::take(&mut p.commands);
    let panels = std::mem::take(&mut p.panels);
    for c in commands {
        crate::shortcuts::set_key(app, c.cmd, None);
    }
    for p in panels {
        app.panels.close(p.panel);
    }
    forget_decorations(app, &id);
    sync_palette(app);
}

fn forget_decorations(app: &mut App, plugin: &str) {
    for (document, set) in app.nexplugins.decorations.remove_plugin(plugin) {
        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == document) {
            t.doc.set_ranges(set, &[]);
        }
    }
}

/// Starts plugin `i` unless it runs.
fn start(app: &mut App, ctx: &egui::Context, i: usize) {
    let p = &mut app.nexplugins.list[i];
    if p.run.is_some() {
        return;
    }
    p.failed = None;
    let started = store::read(&format!("{}.wasm", p.id()))
        .ok_or_else(|| "Its file is missing. Install it again.".to_string())
        .and_then(|wasm| Runtime::start(p.id(), wasm, ctx));
    match started {
        Ok(run) => {
            p.run = Some(run);
            p.waiting.push_front(Queued {
                event: Event::Start {
                    api: API_VERSION,
                    version: env!("CARGO_PKG_VERSION").into(),
                    platform: if crate::platform::IS_WEB {
                        "web".into()
                    } else {
                        std::env::consts::OS.into()
                    },
                },
                user: false,
            });
            ctx.request_repaint();
        }
        Err(e) => failed(app, ctx, i, e),
    }
}

fn failed(app: &mut App, ctx: &egui::Context, i: usize, why: String) {
    let p = &mut app.nexplugins.list[i];
    p.halt();
    p.write_log(&why);
    p.failed = Some(why.clone());
    let (id, name) = (p.id().to_string(), p.manifest.name.clone());
    forget_decorations(app, &id);
    app.notify(ctx, crate::said!("{name} stopped. {why}"));
}

/// The commands and panels of the plugins, in the command palette.
fn sync_palette(app: &mut App) {
    use crate::palette::{Action, Entry};
    let mut entries = Vec::new();
    for p in app.nexplugins.list.iter().filter(|p| p.active()) {
        let mut add = |title: &str, id: i32| {
            entries.push(Entry {
                label: format!("{}: {title}", p.manifest.name),
                action: Action::Command(id),
            });
        };
        for (def, c) in p.manifest.commands.iter().zip(&p.commands) {
            add(&def.title, c.cmd);
        }
        for (def, s) in p.manifest.panels.iter().zip(&p.panels) {
            add(&crate::said!("{} Panel", def.title), s.panel.command());
        }
    }
    let ours = CMD_FIRST..=CMD_PANEL_LAST;
    app.palette
        .entries
        .retain(|e| !matches!(&e.action, Action::Command(id) if ours.contains(id)));
    app.palette.entries.extend(entries);
}

/// "Ctrl+Alt+T" as plugin.toml and plugins.json write it.
fn parse_key(text: &str) -> Option<egui::KeyboardShortcut> {
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    let mut rest = text.trim();
    loop {
        let (flag, len) = match rest {
            r if r.starts_with("Ctrl+") => (&mut ctrl, 5),
            r if r.starts_with("Cmd+") => (&mut ctrl, 4),
            r if r.starts_with("Alt+") => (&mut alt, 4),
            r if r.starts_with("Shift+") => (&mut shift, 6),
            _ => break,
        };
        *flag = true;
        rest = &rest[len..];
    }
    let key = crate::shortcuts::key_by_name(rest)?;
    Some(egui::KeyboardShortcut::new(
        crate::shortcuts::modifiers(ctrl, alt, shift),
        key,
    ))
}

// ----- the Shortcut Mapper --------------------------------------------------

/// The commands of the plugins that are on: number, name and plugin.
pub fn mapper_commands(app: &App) -> Vec<(i32, String, String)> {
    let mut out = Vec::new();
    for p in app.nexplugins.list.iter().filter(|p| p.active()) {
        for (def, c) in p.manifest.commands.iter().zip(&p.commands) {
            out.push((c.cmd, def.title.clone(), p.manifest.name.clone()));
        }
    }
    out
}

/// The entries of the plugins' menus, for the command palette.
pub fn palette_entries(app: &App) -> Vec<(String, i32)> {
    let mut out = Vec::new();
    for p in app.nexplugins.list.iter().filter(|p| p.active()) {
        let path = format!("Plugins: {}", p.manifest.name);
        for (def, c) in p.manifest.commands.iter().zip(&p.commands) {
            out.push((format!("{path}: {}", def.title), c.cmd));
        }
        for (def, s) in p.manifest.panels.iter().zip(&p.panels) {
            out.push((format!("{path}: {} Panel", def.title), s.panel.command()));
        }
    }
    out
}

/// Whether a plugin's command can be used now, and is checked.
pub fn command_state(app: &App, id: i32) -> Option<(bool, bool)> {
    if let Some(p) = panel_of_command(id) {
        return Some((true, app.panels.is_open(p)));
    }
    let (i, c) = app.nexplugins.command_of(id)?;
    let c = &app.nexplugins.list[i].commands[c];
    Some((c.enabled, c.checked))
}

/// The user gave command `cmd` a key, or none.
pub fn set_key(app: &mut App, cmd: i32, key: Option<egui::KeyboardShortcut>) {
    let Some((i, c)) = app.nexplugins.command_of(cmd) else {
        return;
    };
    crate::shortcuts::set_key(app, cmd, key);
    let p = &mut app.nexplugins.list[i];
    let command = p.manifest.commands[c].id.clone();
    let text = key.map(|k| crate::shortcuts::label(&k)).unwrap_or_default();
    p.entry.keys.insert(command, text);
    app.nexplugins.save();
}

// ----- menus and commands ---------------------------------------------------

fn command_button(app: &App, ui: &mut egui::Ui, title: &str, c: &CommandState) -> bool {
    let text = if c.checked {
        format!("✔ {title}")
    } else {
        title.to_string()
    };
    let mut button = egui::Button::new(text);
    if let Some(s) = app.shortcut_text(c.cmd) {
        button = button.shortcut_text(s);
    }
    ui.add_enabled(c.enabled, button).clicked()
}

/// The plugins' submenus in the Plugins menu.
pub fn menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    for p in app.nexplugins.list.iter().filter(|p| p.active()) {
        if p.commands.is_empty() && p.panels.is_empty() {
            continue;
        }
        ui.scroll_menu_button(p.manifest.name.as_str(), |ui| {
            for (def, c) in p.manifest.commands.iter().zip(&p.commands) {
                if command_button(app, ui, &def.title, c) {
                    *clicked = Some(c.cmd);
                }
            }
            if !p.commands.is_empty() && !p.panels.is_empty() {
                ui.separator();
            }
            for (def, s) in p.manifest.panels.iter().zip(&p.panels) {
                let on = if app.panels.is_open(s.panel) {
                    "✔ "
                } else {
                    ""
                };
                if ui.button(crate::said!("{on}{} Panel", def.title)).clicked() {
                    *clicked = Some(s.panel.command());
                }
            }
        });
    }
}

/// The plugins' commands at the end of main menu `name` ("&Edit").
pub fn main_menu(app: &App, ui: &mut egui::Ui, name: &str, clicked: &mut Option<i32>) {
    let name = nex_rc::strip_mnemonic(name);
    let mut first = true;
    for p in app.nexplugins.list.iter().filter(|p| p.active()) {
        for (def, c) in p.manifest.commands.iter().zip(&p.commands) {
            if def.menu.as_deref() != Some(name.as_str()) {
                continue;
            }
            if std::mem::take(&mut first) {
                ui.separator();
            }
            if command_button(app, ui, &def.title, c) {
                *clicked = Some(c.cmd);
            }
        }
    }
}

/// The plugins' entries of the editor's context menu: number, title and
/// whether they can be used.
pub fn context_menu(app: &App) -> Vec<(i32, String, bool)> {
    let mut out = Vec::new();
    for p in app.nexplugins.list.iter().filter(|p| p.active()) {
        for (def, c) in p.manifest.commands.iter().zip(&p.commands) {
            if def.context_menu {
                out.push((c.cmd, def.title.clone(), c.enabled));
            }
        }
    }
    out
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if id == CMD_MANAGER {
        app.nexplugins.manager.open = true;
    } else if let Some(p) = panel_of_command(id) {
        // of a plugin that is on
        if plugin_panel(app, p).is_some() {
            app.panels.toggle(p);
        }
    } else if let Some((i, c)) = app.nexplugins.command_of(id) {
        let p = &app.nexplugins.list[i];
        if p.commands[c].enabled {
            let id = p.manifest.commands[c].id.clone();
            tell(app, ctx, i, Event::Command { id }, true);
        }
    }
}

/// The plugin of a panel, and its number there.
fn plugin_panel(app: &App, panel: Panel) -> Option<(usize, usize)> {
    app.nexplugins.list.iter().enumerate().find_map(|(i, p)| {
        let n = p.panels.iter().position(|s| s.panel == panel)?;
        Some((i, n))
    })
}

/// Hands plugin `i` an event, starting it if need be.
fn tell(app: &mut App, ctx: &egui::Context, i: usize, event: Event, user: bool) {
    start(app, ctx, i);
    let p = &mut app.nexplugins.list[i];
    if p.run.is_some() {
        p.queue(event, user);
        ctx.request_repaint();
    }
}

// ----- installing -----------------------------------------------------------

/// Installs a plugin, or another version of one. It does nothing until the
/// user turned it on and decided about its permissions.
fn install(
    app: &mut App,
    ctx: &egui::Context,
    wasm: &[u8],
    source: Option<String>,
) -> Result<String, String> {
    let manifest = manifest::read(wasm)?;
    let id = manifest.id.clone();
    let old = app.nexplugins.position(&id);
    store::write(&format!("{id}.wasm"), wasm).map_err(|e| format!("It was not saved: {e}"))?;
    let mut entry = Entry::default();
    if let Some(i) = old {
        turn_off(app, i);
        entry = app.nexplugins.list.remove(i).entry;
    }
    entry.source = source;
    let name = format!("{} {}", manifest.name, manifest.version);
    app.nexplugins.broken.remove(&id);
    app.nexplugins.list.push(Plugin::new(manifest, entry));
    app.nexplugins
        .list
        .sort_by_key(|p| p.manifest.name.to_lowercase());
    app.nexplugins.save();
    if let Some(i) = app
        .nexplugins
        .position(&id)
        .filter(|&i| app.nexplugins.list[i].active())
    {
        turn_on(app, ctx, i);
    }
    Ok(name)
}

fn remove(app: &mut App, id: &str) {
    if let Some(i) = app.nexplugins.position(id) {
        turn_off(app, i);
        app.nexplugins.list.remove(i);
    }
    app.nexplugins.broken.remove(id);
    store::remove(&format!("{id}.wasm"));
    store::remove(&format!("{id}.json"));
    app.nexplugins.save();
}

/// The user turned plugin `i` on with the permissions `granted`, or off.
fn set_enabled(app: &mut App, ctx: &egui::Context, i: usize, granted: Option<Vec<Permission>>) {
    turn_off(app, i);
    let p = &mut app.nexplugins.list[i];
    p.entry.enabled = granted.is_some();
    if let Some(granted) = granted {
        p.entry.asked = p.manifest.permissions.clone();
        p.entry.granted = granted;
        turn_on(app, ctx, i);
    }
    app.nexplugins.save();
}

/// The user changed a setting.
fn change_setting(app: &mut App, ctx: &egui::Context, i: usize, key: &str, value: Value) {
    let p = &mut app.nexplugins.list[i];
    let known = p.manifest.settings.iter().find(|s| s.key == key);
    if !known.is_some_and(|s| s.accepts(&value)) {
        return;
    }
    p.entry.settings.insert(key.into(), value.clone());
    app.nexplugins.save();
    if app.nexplugins.list[i].run.is_some() {
        let key = key.into();
        tell(app, ctx, i, Event::SettingChanged { key, value }, true);
    }
}

// ----- every frame ----------------------------------------------------------

pub fn frame(app: &mut App, ctx: &egui::Context) {
    if !app.nexplugins.loaded {
        load(app, ctx);
    }
    manager::show(app, ctx);
    if app.nexplugins.list.is_empty() {
        return;
    }
    watch_documents(app, ctx);
    watch_panels(app, ctx);
    let now = ctx.input(|i| i.time);
    for i in 0..app.nexplugins.list.len() {
        if app.nexplugins.list[i].run.is_none() {
            continue;
        }
        host::poll_requests(app, i);
        let p = &mut app.nexplugins.list[i];
        let mut due = Vec::new();
        p.timers.retain(|(id, at)| {
            let wait = *at <= now;
            if wait {
                due.push(id.clone());
            }
            !wait
        });
        for id in due {
            p.queue(Event::Timer { id }, false);
        }
        pump(app, ctx, i);
        let next = app.nexplugins.list[i]
            .timers
            .iter()
            .map(|t| t.1 - now)
            .min_by(f64::total_cmp);
        if let Some(wait) = next {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait.max(0.0)));
        }
    }
}

/// Lets plugin `i` work: hands it the events that wait and answers its
/// calls.
fn pump(app: &mut App, ctx: &egui::Context, i: usize) {
    // a few events a frame; the rest in the next one
    for _ in 0..8 {
        let p = &mut app.nexplugins.list[i];
        let Some(mut run) = p.run.take() else {
            return;
        };
        if p.ready && p.working.is_none() {
            if let Some(q) = p.waiting.pop_front() {
                match serde_json::to_vec(&q.event) {
                    Ok(json) => {
                        p.working = Some(q.user);
                        run.send(json);
                    }
                    Err(e) => p.write_log(&e.to_string()),
                }
            }
        }
        let work = p.working.is_some();
        let step = run.pump(ctx, work, &mut |json| host::answer(app, ctx, i, json));
        let p = &mut app.nexplugins.list[i];
        p.run = Some(run);
        match step {
            None => return,
            Some(Step::Ready) => p.ready = true,
            Some(Step::Done) => {
                p.working = None;
                p.save_stored();
                if p.waiting.is_empty() {
                    return;
                }
            }
            Some(Step::Failed(why)) => return failed(app, ctx, i, why),
        }
    }
    ctx.request_repaint();
}

/// A plugin in a worker of the web app made a call: answers it at once when
/// that changes nothing in the window, else [`pump`] does in the next frame.
/// A plugin that makes ten calls so does not take ten frames.
#[cfg(target_arch = "wasm32")]
fn between_frames(app: &mut App, ctx: &egui::Context, id: &str) {
    let Some(i) = app.nexplugins.position(id) else {
        return;
    };
    let Some(mut run) = app.nexplugins.list[i].run.take() else {
        return;
    };
    run.answer_now(|json| host::reads_only(json).then(|| host::answer(app, ctx, i, json)));
    app.nexplugins.list[i].run = Some(run);
}

/// What the plugins see of document `index`.
fn document_info(app: &App, index: usize) -> DocumentInfo {
    let tab = &app.tabs[index];
    let active = app.active.min(app.tabs.len() - 1);
    DocumentInfo {
        id: tab.id,
        name: tab.name(),
        path: tab.doc.path.is_some().then(|| tab.full_name()),
        language: crate::lsp::language_of(app, index).name.to_string(),
        revision: tab.doc.revision(),
        dirty: tab.doc.is_dirty(),
        read_only: tab.view.read_only,
        len: tab.doc.len_bytes(),
        lines: tab.doc.len_lines(),
        active: crate::views::document_index(app, active) == index,
    }
}

/// Tells the plugins that listen what happened to the documents.
fn watch_documents(app: &mut App, ctx: &egui::Context) {
    let listens = |p: &Plugin| {
        p.run.is_some() && !p.manifest.events.is_empty() && p.may(&Permission::DocumentsRead)
    };
    let old = std::mem::take(&mut app.nexplugins.seen);
    let mut seen = Seen::default();
    let mut events: Vec<(EventKind, Event)> = Vec::new();
    // the first look: everything is as it was
    let first = old.documents.is_empty();
    for (i, t) in app.tabs.iter().enumerate() {
        if t.split.shadow {
            continue;
        }
        let now = SeenDocument {
            revision: t.doc.revision(),
            dirty: t.doc.is_dirty(),
        };
        let document = || document_info(app, i);
        match old.documents.get(&t.id) {
            None if first => {}
            None => events.push((
                EventKind::DocumentOpened,
                Event::DocumentOpened {
                    document: document(),
                },
            )),
            Some(was) => {
                if was.revision != now.revision {
                    events.push((
                        EventKind::DocumentChanged,
                        Event::DocumentChanged {
                            document: document(),
                        },
                    ));
                }
                if was.dirty && !now.dirty && was.revision == now.revision {
                    events.push((
                        EventKind::DocumentSaved,
                        Event::DocumentSaved {
                            document: document(),
                        },
                    ));
                }
            }
        }
        seen.documents.insert(t.id, now);
    }
    for id in old.documents.keys() {
        if !seen.documents.contains_key(id) {
            app.nexplugins.decorations.remove_document(*id);
            events.push((
                EventKind::DocumentClosed,
                Event::DocumentClosed { document: *id },
            ));
        }
    }
    let active = app.active.min(app.tabs.len() - 1);
    let holder = crate::views::document_index(app, active);
    let sel = app.tabs[active].doc.sel;
    seen.active = app.tabs[holder].id;
    seen.selection = (seen.active, sel.anchor, sel.caret);
    if !first && seen.active != old.active {
        events.push((
            EventKind::DocumentActivated,
            Event::DocumentActivated {
                document: document_info(app, holder),
            },
        ));
    } else if !first && seen.selection != old.selection {
        events.push((
            EventKind::SelectionChanged,
            Event::SelectionChanged {
                document: document_info(app, holder),
            },
        ));
    }
    app.nexplugins.seen = seen;
    if events.is_empty() {
        return;
    }
    for p in app.nexplugins.list.iter_mut().filter(|p| listens(p)) {
        for (kind, event) in &events {
            if p.manifest.events.contains(kind) {
                p.queue(event.clone(), false);
                ctx.request_repaint();
            }
        }
    }
}

/// Tells the plugins which of their panels came into view, and keeps the
/// open ones for the next launch.
fn watch_panels(app: &mut App, ctx: &egui::Context) {
    let mut changed = false;
    for i in 0..app.nexplugins.list.len() {
        let mut opened = Vec::new();
        let p = &mut app.nexplugins.list[i];
        if p.panels.is_empty() {
            continue;
        }
        let mut open = Vec::new();
        for (def, s) in p.manifest.panels.iter().zip(&mut p.panels) {
            let visible = app.panels.visible(s.panel);
            if visible && !s.visible {
                opened.push(def.id.clone());
            }
            s.visible = visible;
            if app.panels.is_open(s.panel) {
                open.push(def.id.clone());
            }
        }
        if open != p.entry.open {
            p.entry.open = open;
            changed = true;
        }
        for panel in opened {
            tell(app, ctx, i, Event::PanelOpened { panel }, false);
        }
    }
    if changed {
        app.nexplugins.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Plugin {
        Plugin::new(manifest::read(sample_wasm()).unwrap(), Entry::default())
    }

    /// The bundled sample is built from the sources beside it.
    #[test]
    fn commands_keep_their_numbers() {
        let mut a = NexPlugins::default();
        let go = a.command_number("p", "go").unwrap();
        assert!(handles(go));
        assert_ne!(a.command_number("p", "stop"), Some(go));
        assert_eq!(a.command_number("p", "go"), Some(go));
        // in another run, with other plugins first
        let mut b = NexPlugins::default();
        b.command_number("x", "y").unwrap();
        assert_eq!(b.command_number("p", "go"), Some(go));
        // one after the other when all are given
        let all: std::collections::HashSet<_> = (0..500)
            .map(|n| a.command_number("q", &n.to_string()).unwrap())
            .collect();
        assert_eq!(all.len(), 500);
    }

    #[test]
    fn the_sample_is_up_to_date() {
        let toml = include_str!("../../../../plugins/todo-lens/plugin.toml");
        assert_eq!(sample().manifest, Manifest::parse(toml).unwrap());
        assert_eq!(sample().id(), SAMPLE_ID);
    }

    #[test]
    fn nothing_is_allowed_before_the_user_said_so() {
        let mut p = sample();
        p.entry.enabled = true;
        assert!(p.needs_consent() && !p.active());
        assert!(!p.may(&Permission::DocumentsRead));
        p.entry.asked = p.manifest.permissions.clone();
        p.entry.granted = vec![Permission::DocumentsRead, Permission::WorkspaceRead];
        assert!(p.active() && p.may(&Permission::DocumentsRead));
        assert!(!p.may(&Permission::DocumentsWrite));
        // granted once, but no longer asked for
        assert!(!p.may(&Permission::WorkspaceRead));
        // an update that wants more asks again
        p.manifest
            .permissions
            .push(Permission::Network("a.com".into()));
        assert!(!p.active());
    }

    #[test]
    fn settings_fall_back_to_their_default() {
        let mut p = sample();
        assert_eq!(p.setting("style"), Some("fill".into()));
        p.entry.settings.insert("style".into(), "box".into());
        assert_eq!(p.setting("style"), Some("box".into()));
        p.entry.settings.insert("style".into(), 3.into());
        assert_eq!(p.setting("style"), Some("fill".into()));
        assert_eq!(p.setting("other"), None);
    }

    #[test]
    fn changes_that_wait_are_told_once() {
        let mut p = sample();
        let changed = |id, revision| Event::DocumentChanged {
            document: DocumentInfo {
                id,
                revision,
                ..Default::default()
            },
        };
        p.queue(changed(1, 1), false);
        p.queue(changed(2, 1), false);
        p.queue(changed(1, 2), false);
        p.queue(Event::Command { id: "a".into() }, true);
        p.queue(Event::Command { id: "a".into() }, true);
        let got: Vec<Event> = p.waiting.into_iter().map(|q| q.event).collect();
        assert_eq!(got[..2], [changed(2, 1), changed(1, 2)]);
        assert_eq!(got.len(), 4);
    }

    #[test]
    fn keys() {
        let k = parse_key("Ctrl+Alt+T").unwrap();
        assert_eq!(crate::shortcuts::label(&k), "Ctrl+Alt+T");
        assert!(parse_key("").is_none() && parse_key("Ctrl+").is_none());
    }
}
