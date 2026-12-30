//! The menu, the console and the running of Plugins > Lua Scripts (see
//! crate::scripts). The interpreter is crate::scripts::engine; here is
//! the window's side: it answers what scripts ask, a slice of every frame.

use super::engine::{self, Engine, FromWorker, Job, Kind, ToWorker, Val, Why};
use super::host::{self, Later, Outcome};
use super::*;
use crate::app::App;
use crate::panels::Panel;
use crate::scroll_menu::UiExt as _;
use egui::{Key, RichText, Ui};
use nex_core::Selection;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};

/// The time of a frame that goes to answering scripts: the rest stays for
/// drawing, so the window is usable while one runs.
const SLICE: Duration = Duration::from_millis(8);
/// How long the app waits for a script that is busy to look at an event
/// that needs an answer, and then for the handlers.
const EVENT_BEGIN: Duration = Duration::from_secs(1);
const EVENT_LIMIT: Duration = Duration::from_secs(10);
/// How long a script in a macro may take.
const MACRO_LIMIT: Duration = Duration::from_secs(60);
/// Lines the console keeps.
const LOG_LINES: usize = 5_000;
const RESCAN: Duration = Duration::from_secs(2);
const STARTUP: &str = "startup.lua";

const EXAMPLES: &[(&str, &str)] = &[
    (
        "sort_by_length.lua",
        include_str!("examples/sort_by_length.lua"),
    ),
    (
        "number_lines.lua",
        include_str!("examples/number_lines.lua"),
    ),
    ("count_words.lua", include_str!("examples/count_words.lua")),
    (
        "last_modified.lua",
        include_str!("examples/last_modified.lua"),
    ),
];

const NEW_SCRIPT: &str = "\
-- `editor` is the active document, `npp` is NotepadEX.
-- Every function: https://www.notepadex.com/docs/extensions/lua-scripts/

editor:map_selections(function(text)
  return text:upper()
end)
";

const STARTUP_SCRIPT: &str = "\
-- Runs when NotepadEX starts: the place for event handlers.
-- `require \"last_modified\"` runs last_modified.lua of this folder.

-- npp.on(\"save\", function(doc)
--   npp.status(\"Saved \" .. doc:name())
-- end)
";

/// Where a script the console names is.
#[derive(Debug, Clone)]
enum Source {
    File(PathBuf),
    Tab(u64),
}

/// What the events are told from: how things were last frame.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    /// Tab id and full name.
    tabs: Vec<(u64, String)>,
    active: u64,
    revision: u64,
    sel: Selection,
}

#[derive(Default)]
pub struct Scripts {
    engine: Option<Engine>,
    /// How many runs are going on, inside each other.
    depth: usize,
    /// Jobs sent that have not begun.
    queued: usize,
    /// What the script waits for.
    later: Option<Later>,
    /// The tabs where the script's undo step is open.
    pub(super) groups: Vec<u64>,
    /// The app waits for a script: it cannot ask the user anything.
    nested: usize,
    event_id: u64,
    /// The event that began, and the one that is done.
    event_begun: u64,
    event_done: u64,
    handlers: HashSet<String>,
    timers: usize,
    seen: Option<Seen>,
    /// The scripts of the folder ("sort.lua", "text/wrap.lua") by command.
    list: Vec<(i32, String)>,
    /// For what others change in the folder.
    look: crate::drives::Look<Vec<String>>,
    started: bool,
    /// The scripts run so far, by the name errors show.
    sources: HashMap<String, Source>,
    last: Option<i32>,
    log: VecDeque<(Kind, String)>,
    input: String,
    history: Vec<String>,
    /// The entry of `history` shown, from the end; 0: what is typed.
    recall: usize,
    focus_input: bool,
    /// New Script...: the name being typed, and what was wrong with it.
    new_name: Option<(String, String)>,
    /// A modal's field gets the focus when it appears.
    focus_modal: bool,
    ctx: Option<egui::Context>,
}

impl Scripts {
    /// The scripts of the folder: command and name.
    pub fn entries(&self) -> Vec<(i32, String)> {
        self.list.clone()
    }

    pub fn id_of(&self, name: &str) -> Option<i32> {
        self.list.iter().find(|(_, n)| n == name).map(|(id, _)| *id)
    }

    fn name_of(&self, id: i32) -> Option<&str> {
        self.list
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, n)| n.as_str())
    }

    fn busy(&self) -> bool {
        self.depth > 0 || self.queued > 0
    }

    fn log(&mut self, kind: Kind, text: &str) {
        for line in text.split('\n') {
            if self.log.len() >= LOG_LINES {
                self.log.pop_front();
            }
            self.log
                .push_back((kind, line.trim_end_matches('\r').replace('\t', "    ")));
        }
    }
}

pub fn dir() -> PathBuf {
    crate::app::config_dir().join("scripts")
}

const MENU: &[(&str, i32)] = &[
    ("Show Script Console", CMD_CONSOLE),
    ("", 0),
    ("New Script...", CMD_NEW),
    ("Run Current Document as Script", CMD_RUN_CURRENT),
    ("Run Last Script Again", CMD_RUN_AGAIN),
    ("Stop Script", CMD_STOP),
    ("", 0),
    ("Edit Startup Script", CMD_STARTUP),
    ("Add Example Scripts", CMD_EXAMPLES),
    ("Open Scripts Folder", CMD_OPEN_FOLDER),
];

pub fn palette_entries() -> Vec<(String, i32)> {
    MENU.iter()
        .filter(|(_, id)| *id != 0)
        .map(|(t, id)| (format!("Lua Scripts: {t}"), *id))
        .chain([(
            "Macro: Convert Recorded Macro to Script".to_string(),
            CMD_CONVERT,
        )])
        .collect()
}

// ---- the scripts folder ---------------------------------------------------

/// The scripts in `dir`: its `.lua` files and those one folder down, but
/// not `lib` (modules for `require`), sorted by name.
fn scan(dir: &Path) -> Vec<String> {
    let lua = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lua"));
    let read = |d: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(d)
            .map(|r| r.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    };
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string());
    let mut out = Vec::new();
    for p in read(dir) {
        let Some(n) = name(&p) else { continue };
        if n.starts_with('.') {
            continue;
        }
        if lua(&p) {
            out.push(n);
        } else if n != "lib" && p.is_dir() {
            for q in read(&p) {
                if let Some(m) = name(&q).filter(|m| lua(&q) && !m.starts_with('.')) {
                    out.push(format!("{n}/{m}"));
                }
            }
        }
    }
    out.sort_by_key(|n| (n.contains('/'), n.to_lowercase()));
    out
}

/// A command for each script: from its name, so that it stays the same
/// when other scripts come and go.
fn numbered(names: Vec<String>) -> Vec<(i32, String)> {
    let mut taken = HashSet::new();
    names
        .into_iter()
        .map(|n| {
            // FNV-1a
            let hash = n.bytes().fold(0x811c_9dc5u32, |h, b| {
                (h ^ b as u32).wrapping_mul(0x0100_0193)
            });
            let mut at = (hash % SCRIPT_IDS as u32) as i32;
            while !taken.insert(at) {
                at = (at + 1) % SCRIPT_IDS;
            }
            (CMD_SCRIPT + at, n)
        })
        .collect()
}

/// Reads the scripts folder again; the palette follows.
pub fn load(app: &mut App) {
    app.scripts.look.done();
    take(app, scan(&dir()));
}

/// The folder has the scripts `names` now.
fn take(app: &mut App, names: Vec<String>) {
    let list = numbered(names);
    if list == app.scripts.list {
        return;
    }
    let palette = &mut app.palette.entries;
    palette.retain(|e| !matches!(e.action, crate::palette::Action::Command(id) if is_script(id)));
    palette.extend(list.iter().map(|(id, n)| crate::palette::Entry {
        label: format!("Lua Scripts: {n}"),
        action: crate::palette::Action::Command(*id),
    }));
    app.scripts.list = list;
}

fn open_script(app: &mut App, path: &Path, text: &str) {
    if !path.exists() {
        let made = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| nex_core::safe_write::write(path, text));
        if let Err(e) = made {
            app.dialogs.message(
                "Lua Scripts",
                crate::said!("Cannot write \"{}\".\n{e}", path.display()),
            );
            return;
        }
        load(app);
    }
    app.open_path(path);
}

// ---- commands -------------------------------------------------------------

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if is_script(id) {
        app.macros.record_command(id, &app.dialogs.find);
        start_script(app, ctx, id);
        return;
    }
    match id {
        CMD_CONSOLE => {
            app.panels.toggle(Panel::ScriptConsole);
            app.scripts.focus_input = app.panels.is_open(Panel::ScriptConsole);
        }
        CMD_NEW => {
            app.scripts.new_name = Some(Default::default());
            app.scripts.focus_modal = true;
        }
        CMD_RUN_CURRENT => {
            let i = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
            let tab = &app.tabs[i];
            let (name, text) = (tab.name(), tab.doc.text());
            let folder = tab
                .doc
                .path
                .as_ref()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf);
            let source = Source::Tab(tab.id);
            app.scripts.sources.insert(name.clone(), source);
            send_job(
                app,
                ctx,
                Job::Script {
                    name,
                    text,
                    dir: folder,
                },
            );
        }
        CMD_RUN_AGAIN => match app.scripts.last {
            Some(id) => start_script(app, ctx, id),
            None => app.notify(ctx, "No script was run yet"),
        },
        CMD_STOP => stop(app, ctx),
        CMD_OPEN_FOLDER => {
            let dir = dir();
            let opened = std::fs::create_dir_all(&dir)
                .and_then(|_| crate::platform::open_with_system(&dir.display().to_string()));
            if let Err(e) = opened {
                app.dialogs.message(
                    "Lua Scripts",
                    crate::said!("Cannot open \"{}\".\n{e}", dir.display()),
                );
            }
        }
        CMD_EXAMPLES => add_examples(app, ctx),
        CMD_STARTUP => open_script(app, &dir().join(STARTUP), STARTUP_SCRIPT),
        CMD_SHORTCUTS => crate::shortcuts::open_mapper(app, crate::shortcuts::PLUGIN_TAB),
        _ => convert_macro(app, ctx, (id - CMD_CONVERT) as usize),
    }
}

fn add_examples(app: &mut App, ctx: &egui::Context) {
    let dir = dir().join("examples");
    let mut added = 0;
    let mut write = || -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        for (name, text) in EXAMPLES {
            let path = dir.join(name);
            // one that was changed stays as it is
            if !path.exists() {
                nex_core::safe_write::write_quick(path, text)?;
                added += 1;
            }
        }
        Ok(())
    };
    match write() {
        Ok(()) if added == 0 => app.notify(ctx, "The example scripts are there already"),
        Ok(()) => app.notify(
            ctx,
            format!("{added} example scripts are in Plugins > Lua Scripts > examples"),
        ),
        Err(e) => app
            .dialogs
            .message("Lua Scripts", format!("Cannot write the examples.\n{e}")),
    }
    load(app);
}

fn convert_macro(app: &mut App, ctx: &egui::Context, index: usize) {
    let Some(steps) = app.macros.steps(index) else {
        app.notify(ctx, "Record a macro first: Macro > Start Recording");
        return;
    };
    let name = app.macros.names().swap_remove(index);
    let text = convert::script(&name, &steps, &|id| host::command_name(app, id));
    app.new_document();
    if let Some(lua) = nex_core::lang::by_name("lua") {
        let id = app.tab().id;
        app.lsp.chosen.insert(id, lua);
    }
    let doc = app.doc();
    doc.insert(&text.replace('\n', doc.eol.as_str()));
    doc.set_caret(0, false);
    app.notify(
        ctx,
        "Save it in the scripts folder to have it in Plugins > Lua Scripts",
    );
}

/// The interpreter, started at the first use.
fn engine<'a>(app: &'a mut App, ctx: &egui::Context) -> Option<&'a Engine> {
    if app.scripts.engine.is_none() {
        let wake = ctx.clone();
        match Engine::start(dir(), move || wake.request_repaint()) {
            Ok(e) => app.scripts.engine = Some(e),
            Err(e) => {
                app.dialogs
                    .message("Lua Scripts", format!("Lua could not start.\n{e}"));
            }
        }
    }
    app.scripts.engine.as_ref()
}

fn send_job(app: &mut App, ctx: &egui::Context, job: Job) {
    if let Some(e) = engine(app, ctx) {
        e.send(ToWorker::Run(job));
        app.scripts.queued += 1;
        ctx.request_repaint();
    }
}

fn start_script(app: &mut App, ctx: &egui::Context, id: i32) {
    let Some(name) = app.scripts.name_of(id).map(str::to_string) else {
        app.notify(ctx, "The script is not in the scripts folder any more");
        return;
    };
    let path = dir().join(&name);
    let text = match std::fs::read(&path) {
        Ok(b) => String::from_utf8_lossy(&b)
            .trim_start_matches('\u{feff}')
            .to_string(),
        Err(e) => {
            app.dialogs.message(
                "Lua Scripts",
                crate::said!("Cannot read \"{}\".\n{e}", path.display()),
            );
            return;
        }
    };
    app.scripts.last = Some(id);
    let folder = path.parent().map(Path::to_path_buf);
    app.scripts.sources.insert(name.clone(), Source::File(path));
    send_job(
        app,
        ctx,
        Job::Script {
            name,
            text,
            dir: folder,
        },
    );
}

/// Runs a script and waits for it: the next step of a macro must find what
/// it did.
pub fn run_now(app: &mut App, ctx: &egui::Context, id: i32) {
    // one that a script started runs when that is done
    let wait = !app.scripts.busy();
    start_script(app, ctx, id);
    if wait && !serve_until(app, ctx, MACRO_LIMIT, |s| !s.busy()) {
        stop(app, ctx);
    }
}

/// Stops the running script; when none runs, takes the event handlers and
/// timers away.
fn stop(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.scripts;
    let Some(e) = &s.engine else { return };
    if s.busy() {
        e.shared.stop.store(true, SeqCst);
        if s.later.take().is_some() {
            e.send(ToWorker::Reply(Err("the script was stopped".into())));
        }
    } else {
        let had = !s.handlers.is_empty() || s.timers > 0;
        e.send(ToWorker::Reset);
        app.notify(
            ctx,
            if had {
                "The event handlers and timers of scripts were removed"
            } else {
                "No script is running"
            },
        );
    }
}

// ---- answering scripts ----------------------------------------------------

/// Handles the next message of the interpreter, waiting up to `wait`.
fn pump(app: &mut App, ctx: &egui::Context, wait: Duration) -> bool {
    let Some(e) = &app.scripts.engine else {
        return false;
    };
    let Some(m) = engine::next(&e.rx, wait) else {
        return false;
    };
    match m {
        FromWorker::Call { op, args } => {
            let nested = app.scripts.nested > 0;
            match host::call(app, ctx, &op, &args, nested) {
                Outcome::Now(r) => {
                    if let Some(e) = &app.scripts.engine {
                        e.send(ToWorker::Reply(r));
                    }
                }
                Outcome::Later(l) => {
                    app.scripts.later = Some(l);
                    app.scripts.focus_modal = true;
                    ctx.request_repaint();
                }
            }
        }
        FromWorker::Print(kind, text) => {
            app.scripts.log(kind, &text);
            if !app.panels.is_open(Panel::ScriptConsole) {
                app.panels.toggle(Panel::ScriptConsole);
            }
        }
        FromWorker::Begin(why) => {
            app.scripts.depth += 1;
            if why == Why::Job {
                app.scripts.queued = app.scripts.queued.saturating_sub(1);
            }
        }
        FromWorker::End => {
            let s = &mut app.scripts;
            s.depth = s.depth.saturating_sub(1);
            if s.depth == 0 {
                let changed = !s.groups.is_empty();
                host::end_changes(app);
                // what a script did is no "change" event, or a handler
                // that changes the document would run for ever
                if changed && app.scripts.seen.is_some() {
                    app.scripts.seen = Some(look(app));
                }
            }
        }
        FromWorker::EventBegin(id) => app.scripts.event_begun = id,
        FromWorker::EventDone(id) => app.scripts.event_done = id,
        FromWorker::Handlers(names, timers) => {
            let s = &mut app.scripts;
            if names.is_empty() {
                s.seen = None;
            }
            s.handlers = names;
            s.timers = timers;
        }
    }
    true
}

/// Answers scripts until `done`; false when it takes longer than `limit`.
fn serve_until(
    app: &mut App,
    ctx: &egui::Context,
    limit: Duration,
    done: impl Fn(&Scripts) -> bool,
) -> bool {
    let Some(shared) = app.scripts.engine.as_ref().map(|e| e.shared.clone()) else {
        return true;
    };
    let end = Instant::now() + limit;
    let before = shared.serving.swap(true, SeqCst);
    app.scripts.nested += 1;
    while !done(&app.scripts) {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        pump(app, ctx, left.min(Duration::from_millis(100)));
    }
    app.scripts.nested -= 1;
    shared.serving.store(before, SeqCst);
    done(&app.scripts)
}

/// Tells the handlers of `name` and waits for them.
fn event_and_wait(app: &mut App, name: &'static str, args: Vec<Val>) {
    if !app.scripts.handlers.contains(name) {
        return;
    }
    let Some(ctx) = app.scripts.ctx.clone() else {
        return;
    };
    app.scripts.event_id += 1;
    let id = app.scripts.event_id;
    let Some(e) = &app.scripts.engine else { return };
    let shared = e.shared.clone();
    e.send(ToWorker::Event {
        name,
        args,
        sync: Some(id),
    });
    // a script that is busy with itself does not hold the save up
    let begun = serve_until(app, &ctx, EVENT_BEGIN, |s| s.event_begun >= id);
    if begun && !serve_until(app, &ctx, EVENT_LIMIT, |s| s.event_done >= id) {
        shared.stop.store(true, SeqCst);
        serve_until(app, &ctx, EVENT_BEGIN, |s| s.event_done >= id);
    }
    shared.cancelled.store(id, SeqCst);
}

fn event(app: &App, name: &'static str, args: Vec<Val>) {
    if let (true, Some(e)) = (app.scripts.handlers.contains(name), &app.scripts.engine) {
        e.send(ToWorker::Event {
            name,
            args,
            sync: None,
        });
    }
}

/// A document is about to be saved: `beforesave` handlers can still change
/// it.
pub fn before_save(app: &mut App, index: usize) {
    let i = crate::views::document_index(app, index);
    let id = app.tabs[i].id;
    event_and_wait(app, "beforesave", vec![id.into()]);
}

pub fn saved(app: &mut App, index: usize) {
    let i = crate::views::document_index(app, index);
    event(app, "save", vec![app.tabs[i].id.into()]);
}

pub fn shutdown(app: &mut App) {
    event_and_wait(app, "shutdown", Vec::new());
    app.scripts.engine = None;
}

fn look(app: &App) -> Seen {
    let i = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    let doc = &app.tabs[i].doc;
    Seen {
        tabs: app
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, _)| crate::views::document_index(app, *i) == *i)
            .map(|(_, t)| (t.id, t.full_name()))
            .collect(),
        active: app.tabs[i].id,
        revision: doc.revision(),
        sel: doc.sel,
    }
}

/// Tells the handlers what happened since the last frame.
fn events(app: &mut App, ctx: &egui::Context) {
    if app.scripts.handlers.is_empty() {
        return;
    }
    let now = look(app);
    let Some(old) = app.scripts.seen.replace(now.clone()) else {
        return;
    };
    for (id, name) in &old.tabs {
        if !now.tabs.iter().any(|(i, _)| i == id) {
            event(app, "close", vec![name.as_str().into()]);
        }
    }
    for (id, _) in &now.tabs {
        if !old.tabs.iter().any(|(i, _)| i == id) {
            let file = app.tabs.iter().any(|t| t.id == *id && t.doc.path.is_some());
            event(app, if file { "open" } else { "new" }, vec![(*id).into()]);
        }
    }
    let id = now.active;
    if id != old.active {
        event(app, "activate", vec![id.into()]);
        return;
    }
    if app.scripts.handlers.contains("char") {
        let editor = egui::Id::unique(("editor", app.tabs[app.active.min(app.tabs.len() - 1)].id));
        if ctx.memory(|m| m.has_focus(editor)) {
            let typed: String = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Text(t) => Some(t.as_str()),
                        egui::Event::Ime(egui::ImeEvent::Commit(t)) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect()
            });
            for c in typed.chars() {
                event(app, "char", vec![id.into(), c.to_string().into()]);
            }
        }
    }
    // while a script runs, the changes are most likely its own
    if app.scripts.busy() {
        return;
    }
    if now.revision != old.revision {
        event(app, "change", vec![id.into()]);
    }
    if now.sel != old.sel {
        event(
            app,
            "select",
            vec![id.into(), now.sel.start().into(), now.sel.end().into()],
        );
    }
}

pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.scripts.ctx.is_none() {
        app.scripts.ctx = Some(ctx.clone());
    }
    let (dir, scripts) = (dir(), &mut app.scripts);
    let news = scripts.look.again(&dir, RESCAN, || {
        let dir = dir.clone();
        let mut before: Vec<String> = scripts.list.iter().map(|(_, n)| n.clone()).collect();
        before.sort();
        move || {
            let names = scan(&dir);
            let mut now = names.clone();
            now.sort();
            (now != before).then_some(names)
        }
    });
    if let Some(names) = news {
        take(app, names);
    }
    if !app.scripts.started {
        app.scripts.started = true;
        let off = crate::npp::DISABLED.load(SeqCst);
        if let (false, Some(id)) = (off, app.scripts.id_of(STARTUP)) {
            start_script(app, ctx, id);
            app.scripts.last = None;
        }
    }
    new_script_ui(app, ctx);
    let Some(shared) = app.scripts.engine.as_ref().map(|e| e.shared.clone()) else {
        return;
    };
    events(app, ctx);
    answer_later(app, ctx);
    shared.serving.store(true, SeqCst);
    let end = Instant::now() + SLICE;
    // a script asks one thing after the other: wait a moment for the next
    while Instant::now() < end && pump(app, ctx, Duration::from_micros(500)) {}
    shared.serving.store(false, SeqCst);
    // what came before the flag was down woke nobody
    if pump(app, ctx, Duration::ZERO) {
        ctx.request_repaint();
    }
}

// ---- questions of scripts ---------------------------------------------------

fn answer_later(app: &mut App, ctx: &egui::Context) {
    let Some(mut later) = app.scripts.later.take() else {
        return;
    };
    let focus = std::mem::take(&mut app.scripts.focus_modal);
    let mut answer: Option<Val> = None;
    let (enter, escape) = ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    let id = egui::Id::unique("script_question");
    let modal = |title: &str, add: &mut dyn FnMut(&mut Ui)| {
        egui::Modal::new(id).show(ctx, |ui| {
            ui.set_min_width(crate::narrow::width(ui.ctx(), 320.0));
            ui.set_max_width(crate::narrow::width(ui.ctx(), 560.0));
            ui.heading(title);
            ui.add_space(8.0);
            add(ui);
        });
    };
    match &mut later {
        Later::Closed(id) => {
            let open = app.tabs.iter().any(|t| t.id == *id);
            if !open || !app.close_queue.contains(id) {
                answer = Some(Val::Bool(!open));
            }
        }
        Later::Message { title, text } => modal(title, &mut |ui| {
            scrolled(ui, text);
            ui.add_space(12.0);
            buttons(ui, &["OK"], |_| answer = Some(Val::Nil));
            if !focus && (enter || escape) {
                answer = Some(Val::Nil);
            }
        }),
        Later::Confirm { title, text } => modal(title, &mut |ui| {
            scrolled(ui, text);
            ui.add_space(12.0);
            buttons(ui, &["Yes", "No"], |b| answer = Some(Val::Bool(b == 0)));
            if !focus && (enter || escape) {
                answer = Some(Val::Bool(enter));
            }
        }),
        Later::Prompt { title, text, value } => modal(title, &mut |ui| {
            ui.label(text.as_str());
            ui.add_space(4.0);
            let r = ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY));
            crate::a11y::rename(&r, text);
            if focus {
                r.request_focus();
            }
            ui.add_space(12.0);
            let mut chosen = None;
            buttons(ui, &["OK", "Cancel"], |b| chosen = Some(b));
            if chosen == Some(0) || (!focus && enter) {
                answer = Some(Val::Str(value.clone()));
            } else if chosen == Some(1) || escape {
                answer = Some(Val::Nil);
            }
        }),
        Later::Choose {
            title,
            items,
            filter,
        } => modal(title, &mut |ui| {
            let r = ui.add(
                egui::TextEdit::singleline(filter)
                    .hint_text("Filter")
                    .desired_width(f32::INFINITY),
            );
            if focus {
                r.request_focus();
            }
            ui.add_space(4.0);
            let wanted = filter.to_lowercase();
            let shown: Vec<usize> = (0..items.len())
                .filter(|&i| items[i].to_lowercase().contains(&wanted))
                .collect();
            let row = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .auto_shrink([false, true])
                .show_rows(ui, row, shown.len(), |ui, rows| {
                    for n in rows {
                        let i = shown[n];
                        if ui.selectable_label(n == 0, items[i].as_str()).clicked() {
                            answer = Some(Val::from(i + 1));
                        }
                    }
                });
            if !focus && enter {
                answer = shown.first().map(|i| Val::from(i + 1));
            }
            ui.add_space(12.0);
            buttons(ui, &["Cancel"], |_| answer = Some(Val::Nil));
            if escape {
                answer = Some(Val::Nil);
            }
        }),
    }
    match (answer, &app.scripts.engine) {
        (Some(v), Some(e)) => e.send(ToWorker::Reply(Ok(v))),
        _ => app.scripts.later = Some(later),
    }
}

fn scrolled(ui: &mut Ui, text: &str) {
    egui::ScrollArea::vertical()
        .max_height(400.0)
        .show(ui, |ui| ui.label(text));
}

/// Buttons at the right, the first one leftmost.
fn buttons(ui: &mut Ui, names: &[&str], mut clicked: impl FnMut(usize)) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        for (i, name) in names.iter().enumerate().rev() {
            if ui
                .add_sized([75.0, 22.0], egui::Button::new(*name))
                .clicked()
            {
                clicked(i);
            }
        }
    });
}

/// Lua Scripts > New Script...
fn new_script_ui(app: &mut App, ctx: &egui::Context) {
    let Some((mut name, mut error)) = app.scripts.new_name.take() else {
        return;
    };
    let focus = std::mem::take(&mut app.scripts.focus_modal);
    let (enter, escape) = ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    let (mut ok, mut cancel) = (!focus && enter, escape);
    egui::Modal::new(egui::Id::unique("new_script")).show(ctx, |ui| {
        ui.set_min_width(crate::narrow::width(ui.ctx(), 320.0));
        ui.heading("New Script");
        ui.add_space(8.0);
        let label = ui.label("Name:");
        let r = ui
            .add(
                egui::TextEdit::singleline(&mut name)
                    .hint_text("my_script.lua")
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(label.id);
        if focus {
            r.request_focus();
        }
        if !error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &error);
        }
        ui.add_space(12.0);
        buttons(ui, &["Create", "Cancel"], |b| {
            ok |= b == 0;
            cancel |= b == 1;
        });
    });
    if cancel {
        return;
    }
    if ok {
        let mut file = name.trim().to_string();
        if !file.to_lowercase().ends_with(".lua") {
            file.push_str(".lua");
        }
        let path = dir().join(&file);
        if name.trim().is_empty() {
            error = "Give the script a name.".into();
        } else if let Err(e) = crate::folder_ops::valid_name(&file) {
            error = e;
        } else if path.exists() {
            error = format!("There is a script \"{file}\" already.");
        } else {
            open_script(app, &path, NEW_SCRIPT);
            return;
        }
    }
    app.scripts.new_name = Some((name, error));
}

// ---- menus ------------------------------------------------------------------

/// Plugins > Lua Scripts.
pub fn menu(app: &App, ui: &mut Ui, clicked: &mut Option<i32>) {
    let s = &app.scripts;
    let item = |ui: &mut Ui, title: &str, id: i32, on: bool, clicked: &mut Option<i32>| {
        let mut button = egui::Button::new(title);
        if let Some(k) = app.shortcut_text(id) {
            button = button.shortcut_text(k);
        }
        if ui.add_enabled(on, button).clicked() {
            *clicked = Some(id);
        }
    };
    ui.scroll_menu_button("Lua Scripts", |ui| {
        for (title, id) in MENU {
            if *id == 0 {
                ui.separator();
                continue;
            }
            let on = match *id {
                CMD_RUN_AGAIN => s.last.is_some(),
                CMD_STOP => s.busy() || !s.handlers.is_empty() || s.timers > 0,
                _ => true,
            };
            let title = match *id {
                CMD_CONSOLE if app.panels.is_open(Panel::ScriptConsole) => format!("✔ {title}"),
                CMD_STOP if on && !s.busy() => "Remove Event Handlers and Timers".into(),
                _ => title.to_string(),
            };
            item(ui, &title, *id, on, clicked);
        }
        if s.list.is_empty() {
            return;
        }
        ui.separator();
        for (id, name) in s.list.iter().filter(|(_, n)| !n.contains('/')) {
            item(ui, name.trim_end_matches(".lua"), *id, true, clicked);
        }
        // the folders, each a menu
        let mut folders: Vec<&str> = s
            .list
            .iter()
            .filter_map(|(_, n)| n.split_once('/').map(|(f, _)| f))
            .collect();
        folders.dedup();
        for folder in folders {
            ui.scroll_menu_button(folder, |ui| {
                for (id, name) in &s.list {
                    if let Some((_, n)) = name.split_once('/').filter(|(f, _)| *f == folder) {
                        item(ui, n.trim_end_matches(".lua"), *id, true, clicked);
                    }
                }
            });
        }
        ui.separator();
        if ui.button("Modify Shortcut...").clicked() {
            *clicked = Some(CMD_SHORTCUTS);
        }
    });
}

/// Macro > Convert Macro to Script.
pub fn macro_menu(app: &App, ui: &mut Ui, clicked: &mut Option<i32>) {
    let m = &app.macros;
    ui.separator();
    let any = !m.current.is_empty() || !m.saved.is_empty();
    ui.add_enabled_ui(any && !m.recording, |ui| {
        ui.scroll_menu_button("Convert Macro to Script", |ui| {
            for (i, name) in m.names().iter().enumerate() {
                let fits = m.steps(i).is_some() && i as i32 <= CMD_CONVERT_LAST - CMD_CONVERT;
                if fits && ui.button(name.as_str()).clicked() {
                    *clicked = Some(CMD_CONVERT + i as i32);
                }
            }
        });
    });
}

// ---- the console --------------------------------------------------------------

/// The script and line a message names ("sort.lua:3: ..."), when it is one
/// that was run.
fn place(line: &str, sources: &HashMap<String, Source>) -> Option<(String, usize)> {
    let line = line.trim_start();
    let (name, rest) = sources
        .keys()
        .filter_map(|n| Some((n, line.strip_prefix(n.as_str())?.strip_prefix(':')?)))
        .max_by_key(|(n, _)| n.len())?;
    let digits = rest.split(':').next()?;
    Some((name.clone(), digits.parse().ok()?))
}

fn go_to(app: &mut App, name: &str, line: usize) {
    match app.scripts.sources.get(name).cloned() {
        Some(Source::File(path)) => app.open_path(&path),
        Some(Source::Tab(id)) => match app.tabs.iter().position(|t| t.id == id) {
            Some(i) => app.activate(i),
            None => return,
        },
        None => return,
    }
    let tab = app.tab();
    let line = line.saturating_sub(1).min(tab.doc.len_lines() - 1);
    let at = tab.doc.line_start(line);
    tab.doc.set_caret(at, false);
    tab.view.reveal_caret = true;
}

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let t = app.theme;
    let ctx = ui.ctx().clone();
    let mut command = None;
    // the dock takes the size of what is in it: keep the one it has
    ui.expand_to_include_rect(ui.max_rect());
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let s = &mut app.scripts;
                if ui
                    .add_enabled(s.busy(), egui::Button::new("Stop"))
                    .clicked()
                {
                    command = Some(CMD_STOP);
                }
                if ui
                    .add_enabled(s.last.is_some(), egui::Button::new("Run Again"))
                    .clicked()
                {
                    command = Some(CMD_RUN_AGAIN);
                }
                if ui.button("Clear").clicked() {
                    s.log.clear();
                }
                if ui
                    .add_enabled(!s.log.is_empty(), egui::Button::new("Copy All"))
                    .clicked()
                {
                    let all: Vec<&str> = s.log.iter().map(|(_, l)| l.as_str()).collect();
                    ctx.copy_text(all.join("\n"));
                }
                if s.busy() {
                    ui.label(RichText::new("Running…").weak());
                } else if !s.handlers.is_empty() || s.timers > 0 {
                    let mut names: Vec<&str> = s.handlers.iter().map(String::as_str).collect();
                    names.sort_unstable();
                    let mut text = String::new();
                    if !names.is_empty() {
                        text = crate::said!("Handles {}", names.join(", "));
                    }
                    if s.timers > 0 {
                        let sep = if text.is_empty() { "" } else { " · " };
                        let many = if s.timers == 1 { "" } else { "s" };
                        text += &crate::said!("{sep}{} timer{many}", s.timers);
                    }
                    ui.label(RichText::new(text).weak());
                    if ui
                        .button("Remove")
                        .on_hover_text("Take away the event handlers and timers of scripts")
                        .clicked()
                    {
                        command = Some(CMD_STOP);
                    }
                }
            });
        });
    // the line to type in stays at the bottom, the output fills the rest
    let input_h = 26.0;
    let mut jump = None;
    let font = egui::FontId::monospace(12.0);
    let row = ui.fonts_mut(|f| f.row_height(&font));
    let height = (ui.available_height() - input_h).max(row);
    egui::ScrollArea::both()
        .id_salt("script_console")
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show_rows(ui, row, app.scripts.log.len(), |ui, rows| {
            ui.spacing_mut().interact_size.y = row;
            for (kind, line) in app.scripts.log.range(rows) {
                let colour = match kind {
                    Kind::Input => t.dim_text,
                    Kind::Output => t.text,
                    Kind::Error => ui.visuals().error_fg_color,
                };
                let shown = if line.is_empty() { " " } else { line };
                let text = RichText::new(shown).font(font.clone()).color(colour);
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    let at = (*kind == Kind::Error)
                        .then(|| place(line, &app.scripts.sources))
                        .flatten();
                    match at {
                        Some(at) => {
                            let r = ui
                                .add(
                                    egui::Label::new(text.underline())
                                        .extend()
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Go to this line");
                            if r.clicked() {
                                jump = Some(at);
                            }
                        }
                        None => {
                            ui.add(egui::Label::new(text).extend());
                        }
                    }
                });
            }
        });
    let mut submit = None;
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        ui.label(RichText::new(">").font(font.clone()).color(t.dim_text));
        let s = &mut app.scripts;
        let r = ui.add(
            egui::TextEdit::singleline(&mut s.input)
                .font(font.clone())
                .hint_text("Lua, such as editor:line_count()")
                .desired_width(f32::INFINITY),
        );
        crate::a11y::rename(&r, "Lua to run");
        if std::mem::take(&mut s.focus_input) {
            r.request_focus();
        }
        if r.has_focus() {
            // the lines typed before, with Up and Down
            let (up, down) =
                ui.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown)));
            let recall = match (up, down) {
                (true, _) => (s.recall + 1).min(s.history.len()),
                (_, true) => s.recall.saturating_sub(1),
                _ => s.recall,
            };
            if recall != s.recall {
                s.recall = recall;
                s.input = match recall {
                    0 => String::new(),
                    n => s.history[s.history.len() - n].clone(),
                };
            }
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            s.focus_input = true;
            if !s.input.trim().is_empty() {
                submit = Some(std::mem::take(&mut s.input));
            }
        }
    });
    if let Some(line) = submit {
        let s = &mut app.scripts;
        s.log(Kind::Input, &format!("> {line}"));
        if s.history.last() != Some(&line) {
            s.history.push(line.clone());
        }
        s.recall = 0;
        send_job(app, &ctx, Job::Console(line));
    }
    if let Some((name, line)) = jump {
        go_to(app, &name, line);
    }
    if let Some(id) = command {
        run(app, &ctx, id);
    }
}
