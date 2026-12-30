//! Beyond Notepad++: a quick note from anywhere.
//!
//! A shortcut that works in every program (`Ctrl+Alt+Shift+M` unless the
//! settings say otherwise) opens a small window in front of whatever is on
//! the screen. What is typed there goes to today's daily note, the
//! Scratchpad or the tasks file on Enter, and the program used before has
//! the keyboard again. File > Quick Note and the menu of the tray icon open
//! the window too.
//!
//! NotepadEX has to be running; its own window can be in the tray or
//! minimized. The system gives a shortcut to one process only: of several
//! NotepadEX windows the first one has it, and when that one closes another
//! takes it over. Wayland has no such shortcuts for programs.
//!
//! The window is a viewport that draws itself (`show_viewport_deferred`), so
//! typing in it does not draw the main window. It shares [`State`] with the
//! main window, which does the saving in [`poll`].

use crate::app::App;
use crate::theme::Theme;
use egui::{Id, Key, Modifiers, Ui, ViewportBuilder, ViewportCommand, ViewportId};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const CMD_QUICK_NOTE: i32 = 903_710;
pub const CMD_SETTINGS: i32 = 903_711;

const TITLE: &str = "Quick Note";
const SETTINGS_FILE: &str = "quicknote.ini";
/// What was typed and not added when NotepadEX closed.
const DRAFT_FILE: &str = "quicknote-draft.txt";
/// The size of the window, in points.
const SIZE: egui::Vec2 = egui::vec2(480.0, 154.0);
/// A shortcut that could not be had is asked for again after this long.
const RETRY: Duration = Duration::from_secs(5);

pub fn handles(id: i32) -> bool {
    (CMD_QUICK_NOTE..=CMD_SETTINGS).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("File: Quick Note", CMD_QUICK_NOTE),
        ("File: Quick Note Settings", CMD_SETTINGS),
    ]
    .into_iter()
    .map(|(t, id)| (t.to_string(), id))
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_QUICK_NOTE => open(app, ctx),
        CMD_SETTINGS => {
            let s = app.quick_note.settings().clone();
            let keys = Keys::parse(&s.shortcut).unwrap_or_default();
            let stays = crate::tray::action(app).on_close();
            app.quick_note.edit = Some(Edit { s, keys, stays });
        }
        _ => {}
    }
}

// ----- the shortcut ----------------------------------------------------------------

/// The keys the settings window offers, besides letters, digits and F1 to F24.
const NAMED: &[&str] = &[
    "Space", "Insert", "Delete", "Home", "End", "PageUp", "PageDown", "Up", "Down", "Left", "Right",
];

fn key_names() -> Vec<String> {
    ('A'..='Z')
        .chain('0'..='9')
        .map(String::from)
        .chain((1..=24).map(|n| format!("F{n}")))
        .chain(NAMED.iter().map(|n| n.to_string()))
        .collect()
}

/// A shortcut for the whole system: "Ctrl+Alt+Shift+M".
#[derive(Debug, Clone, PartialEq, Eq)]
struct Keys {
    ctrl: bool,
    alt: bool,
    shift: bool,
    /// The Windows key (Command on a Mac).
    win: bool,
    key: String,
}

/// The name of the Windows key here.
const WIN: &str = if cfg!(target_os = "macos") {
    "Cmd"
} else if cfg!(windows) {
    "Win"
} else {
    "Super"
};

impl Default for Keys {
    /// "M" for memo. Not Ctrl+Alt with a letter: that is AltGr, which types
    /// characters on many keyboards; nor a letter that has one with AltGr
    /// and Shift on the US international keyboard.
    fn default() -> Self {
        Keys {
            ctrl: true,
            alt: true,
            shift: true,
            win: false,
            key: "M".into(),
        }
    }
}

impl Keys {
    fn parse(text: &str) -> Option<Keys> {
        let mut keys = Keys {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: String::new(),
        };
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let key = parts.pop()?;
        for p in parts {
            match p.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => keys.ctrl = true,
                "alt" | "option" => keys.alt = true,
                "shift" => keys.shift = true,
                "win" | "super" | "cmd" | "command" | "meta" => keys.win = true,
                _ => return None,
            }
        }
        keys.key = key_names()
            .into_iter()
            .find(|n| n.eq_ignore_ascii_case(key))?;
        Some(keys)
    }

    /// Why this would get in the way of typing, if it would.
    fn problem(&self) -> Option<&'static str> {
        let function = self.key.len() > 1 && self.key.starts_with('F');
        (!function && !self.ctrl && !self.alt && !self.win)
            .then_some("Add Ctrl or Alt, or you could not type this key any more.")
    }

    /// As the crate global-hotkey reads it.
    fn spec(&self) -> String {
        let mut out = String::new();
        for (on, name) in [
            (self.ctrl, "control+"),
            (self.alt, "alt+"),
            (self.shift, "shift+"),
            (self.win, "super+"),
        ] {
            if on {
                out.push_str(name);
            }
        }
        out + &self.key
    }
}

impl std::fmt::Display for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.win, WIN),
        ] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&self.key)
    }
}

/// How it stands with the shortcut.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Status {
    #[default]
    Off,
    On,
    /// Another NotepadEX window has it.
    OtherWindow,
    /// Another program has it, or the system does not give it.
    Taken,
    /// The system has no shortcuts for all programs.
    Unsupported,
    /// `settings.json` names no key.
    Unreadable,
}

/// The shortcut was pressed, and [`poll`] has not seen it yet.
static PRESSED: AtomicBool = AtomicBool::new(false);

struct Hotkey {
    /// The settings it was asked for with: on, and the keys.
    asked: (bool, String),
    at: Instant,
    status: Status,
    manager: Option<global_hotkey::GlobalHotKeyManager>,
    held: Option<global_hotkey::hotkey::HotKey>,
}

impl Hotkey {
    fn release(&mut self) {
        if let (Some(m), Some(k)) = (&self.manager, self.held.take()) {
            let _ = m.unregister(k);
        }
    }
}

/// Asks the system for the shortcut of the settings, once they change, and
/// again while somebody else has it.
fn sync_hotkey(app: &mut App, ctx: &egui::Context) {
    let s = app.quick_note.settings();
    let want = (s.enabled, s.shortcut.clone());
    if let Some(h) = &app.quick_note.hotkey {
        let waits = matches!(h.status, Status::OtherWindow | Status::Taken);
        if h.asked == want && !(waits && h.at.elapsed() >= RETRY) {
            return;
        }
    }
    let mut h = app.quick_note.hotkey.take().unwrap_or_else(|| Hotkey {
        asked: (false, String::new()),
        at: Instant::now(),
        status: Status::Off,
        manager: None,
        held: None,
    });
    h.release();
    h.status = if want.0 {
        register(&mut h, ctx, &want.1)
    } else {
        Status::Off
    };
    if h.status == Status::OtherWindow {
        // to be there when that window closes
        ctx.request_repaint_after(RETRY + Duration::from_millis(100));
    }
    h.asked = want;
    h.at = Instant::now();
    app.quick_note.hotkey = Some(h);
}

fn register(h: &mut Hotkey, ctx: &egui::Context, shortcut: &str) -> Status {
    use global_hotkey::{hotkey::HotKey, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
    let Some(keys) = Keys::parse(shortcut) else {
        return Status::Unreadable;
    };
    if crate::outside::kept_in("hotkey", &keys.to_string()) {
        return Status::On;
    }
    // (the unit tests take no keys from whoever runs them either)
    if cfg!(test) {
        return Status::Off;
    }
    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if cfg!(target_os = "linux") && (set("WAYLAND_DISPLAY") || !set("DISPLAY")) {
        return Status::Unsupported;
    }
    let Ok(key) = keys.spec().parse::<HotKey>() else {
        return Status::Unreadable;
    };
    if h.manager.is_none() {
        let ctx = ctx.clone();
        // (only the first call counts)
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed {
                front::remember();
                PRESSED.store(true, Ordering::Relaxed);
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }));
        h.manager = GlobalHotKeyManager::new().ok();
    }
    let Some(manager) = &h.manager else {
        return Status::Unsupported;
    };
    match manager.register(key) {
        Ok(()) => {
            h.held = Some(key);
            Status::On
        }
        Err(_) => {
            let others = crate::multiwindow::others(&crate::multiwindow::registry_dir());
            if others.is_empty() {
                Status::Taken
            } else {
                Status::OtherWindow
            }
        }
    }
}

// ----- settings --------------------------------------------------------------------

/// Where a note goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Daily,
    Scratchpad,
    Tasks,
}

impl Target {
    const ALL: [(Target, &'static str, &'static str, Key); 3] = [
        (Target::Daily, "daily", "Daily Note", Key::Num1),
        (Target::Scratchpad, "scratchpad", "Scratchpad", Key::Num2),
        (Target::Tasks, "tasks", "Tasks", Key::Num3),
    ];
    pub const WORDS: &'static [&'static str] = &["daily", "scratchpad", "tasks"];

    fn word(self) -> &'static str {
        Target::ALL.iter().find(|t| t.0 == self).map_or("", |t| t.1)
    }
}

/// The settings, kept in `quicknote.ini`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The shortcut is taken from the system.
    enabled: bool,
    shortcut: String,
    /// Where the last note went.
    target: Target,
    /// Notes in the daily note start with the time.
    time: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: true,
            shortcut: Keys::default().to_string(),
            target: Target::Daily,
            time: true,
        }
    }
}

impl Settings {
    fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "enabled" => s.enabled = v == "1",
                "shortcut" if !v.is_empty() => s.shortcut = v.into(),
                "target" => {
                    if let Some(t) = Target::ALL.iter().find(|t| t.1 == v) {
                        s.target = t.0;
                    }
                }
                "time" => s.time = v == "1",
                _ => {}
            }
        }
        s
    }

    fn to_text(&self) -> String {
        format!(
            "enabled={}\nshortcut={}\ntarget={}\ntime={}\n",
            u8::from(self.enabled),
            self.shortcut,
            self.target.word(),
            u8::from(self.time)
        )
    }
}

#[cfg(test)]
pub fn default_text() -> String {
    Settings::default().to_text()
}

// ----- state -----------------------------------------------------------------------

/// What the window and the main window both see.
struct State {
    open: bool,
    text: String,
    target: Target,
    /// Why the last note was not added.
    error: Option<String>,
    /// Enter was pressed: [`poll`] adds the note.
    add: bool,
    /// The native window was made and is still hidden.
    hidden: bool,
    /// The field takes the keyboard.
    focus: bool,
    /// The window had the keyboard since it opened.
    focused: bool,
    theme: Theme,
}

type Shared = Arc<Mutex<State>>;

fn lock(s: &Shared) -> MutexGuard<'_, State> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

/// The settings window: the settings being edited.
struct Edit {
    s: Settings,
    keys: Keys,
    /// Preferences > MISC.: closing the window leaves NotepadEX in the tray.
    stays: bool,
}

#[derive(Default)]
pub struct QuickNote {
    settings: Option<Settings>,
    edit: Option<Edit>,
    hotkey: Option<Hotkey>,
    /// Made when the window opens for the first time.
    state: Option<Shared>,
}

impl QuickNote {
    fn settings(&mut self) -> &mut Settings {
        self.settings.get_or_insert_with(|| {
            crate::settings_json::stores::read(SETTINGS_FILE)
                .map(|t| Settings::parse(&t))
                .unwrap_or_default()
        })
    }

    /// `settings.json` changed them.
    pub fn reload_settings(&mut self) {
        self.settings = None;
    }

    fn store(&mut self) {
        let text = self.settings().to_text();
        let _ = crate::settings_json::stores::write(SETTINGS_FILE, &text);
    }

    /// The shortcut, while it works.
    pub fn shortcut(&self) -> Option<String> {
        let h = self.hotkey.as_ref()?;
        (h.status == Status::On).then(|| Keys::parse(&h.asked.1).map(|k| k.to_string()))?
    }
}

fn viewport_id() -> ViewportId {
    crate::os_window::viewport_id("quick-note")
}

/// Opens the window, or brings it to the front.
pub fn open(app: &mut App, ctx: &egui::Context) {
    if app.is_locked() {
        // what was typed before may be in it: the password first
        crate::tray::restore(app, ctx);
        return;
    }
    let target = app.quick_note.settings().target;
    let theme = app.theme;
    let state = app.quick_note.state.get_or_insert_with(|| {
        let draft = crate::app::read_config(DRAFT_FILE).unwrap_or_default();
        if !draft.is_empty() {
            let _ = crate::app::write_config(DRAFT_FILE, "");
        }
        Arc::new(Mutex::new(State {
            open: false,
            text: draft,
            target,
            error: None,
            add: false,
            hidden: false,
            focus: false,
            focused: false,
            theme,
        }))
    });
    {
        let mut s = lock(state);
        s.focus = true;
        if s.open {
            ctx.send_viewport_cmd_to(viewport_id(), ViewportCommand::Focus);
        } else {
            s.open = true;
            s.target = target;
            s.hidden = true;
            s.focused = false;
        }
    }
    if crate::os_window::native(ctx) {
        // the window is made by a frame of the main one, which there is
        // none of while that is minimized
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::RequestPaintWhileHidden);
    } else if app.tray.hidden || ctx.input(|i| i.viewport().minimized == Some(true)) {
        // drawn inside the main window, which has to be there then
        crate::tray::restore(app, ctx);
    }
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// NotepadEX locks: the window goes, and what was typed is there when it
/// opens again. (A note that was just added still goes to its file.)
pub fn put_away(app: &mut App) {
    if let Some(s) = &app.quick_note.state {
        lock(s).open = false;
    }
}

/// Called every pass, also while the main window is hidden (`App::logic`).
pub fn poll(app: &mut App, ctx: &egui::Context) {
    sync_hotkey(app, ctx);
    if PRESSED.swap(false, Ordering::Relaxed) {
        let shown = app.quick_note.state.as_ref().is_some_and(|s| {
            let s = lock(s);
            s.open && s.focused
        });
        if shown {
            // pressed again: away with it, what was typed is kept
            if let Some(s) = &app.quick_note.state {
                lock(s).open = false;
            }
            front::give_back();
            ctx.send_viewport_cmd_to(viewport_id(), ViewportCommand::Visible(false));
        } else {
            open(app, ctx);
        }
    }
    let Some(state) = app.quick_note.state.clone() else {
        return;
    };
    let (text, target) = {
        let mut s = lock(&state);
        s.theme = app.theme;
        if !std::mem::take(&mut s.add) {
            return;
        }
        (s.text.clone(), s.target)
    };
    match add(app, target, &text) {
        Ok(name) => {
            let mut s = lock(&state);
            s.text.clear();
            s.error = None;
            drop(s);
            if app.quick_note.settings().target != target {
                app.quick_note.settings().target = target;
                app.quick_note.store();
            }
            app.notify(ctx, crate::said!("Added to {name}"));
        }
        Err(e) => {
            // back again, with the text
            lock(&state).error = Some(e);
            open(app, ctx);
        }
    }
}

/// The window closes: another one may have the shortcut. (It is asked for
/// again if this one stays.)
pub fn let_go(app: &mut App) {
    if let Some(mut h) = app.quick_note.hotkey.take() {
        h.release();
    }
}

/// NotepadEX closes: a note that was not added is there the next time.
pub fn on_exit(app: &mut App) {
    let_go(app);
    if let Some(state) = &app.quick_note.state {
        let s = lock(state);
        if !s.text.trim().is_empty() {
            let _ = crate::app::write_config(DRAFT_FILE, &s.text);
        }
    }
}

// ----- adding a note ---------------------------------------------------------------

/// Adds `text` to where it goes, and returns the name of that file.
fn add(app: &mut App, target: Target, text: &str) -> Result<String, String> {
    let lines: Vec<&str> = text.trim().lines().map(str::trim_end).collect();
    if crate::cmdline::saving_forbidden(app) {
        return Err("NotepadEX was started with -fullReadOnlySavingForbidden".into());
    }
    match target {
        Target::Daily => {
            let secs = crate::platform::clock_secs();
            let (path, _) = crate::notes::make_daily(&crate::notes::Settings::load(), secs)
                .map_err(|(path, e)| crate::said!("Can't make \"{}\": {e}", path.display()))?;
            let time = app.quick_note.settings().time;
            let time = time.then(|| crate::notes::format_date("HH:mm", secs));
            change(app, &path, |doc| append(doc, &lines, time.as_deref()))?;
            Ok(crate::todo::scan::file_name(&path))
        }
        Target::Scratchpad => {
            let path = crate::notes::scratchpad_path();
            if !path.exists() {
                crate::notes::store_text(&path, "").map_err(|e| e.to_string())?;
            }
            change(app, &path, |doc| append(doc, &lines, None))?;
            Ok(crate::native_lang::ui("the Scratchpad").into_owned())
        }
        Target::Tasks => {
            let path = app.todo.settings().tasks_file();
            let today = crate::todo::date::today();
            // each line a task, whatever list marks it was typed with
            let tasks: Vec<String> = lines
                .iter()
                .filter(|l| !l.trim().is_empty())
                .map(|line| {
                    let line = crate::todo::item::Line::parse(line)
                        .map_or_else(|| line.to_string(), |l| l.body);
                    crate::todo::item::quick(&line, today).body
                })
                .collect();
            if tab_of(app, &path).is_some() {
                change(app, &path, |doc| {
                    for body in &tasks {
                        crate::todo::append(doc, &format!("- [ ] {body}"));
                    }
                })?;
            } else {
                for body in &tasks {
                    crate::todo::add_task(app, body, None)?;
                }
            }
            Ok(crate::todo::scan::file_name(&path))
        }
    }
}

/// The tab that holds the document of the file `path`.
fn tab_of(app: &App, path: &Path) -> Option<usize> {
    let i = app.tabs.iter().position(|t| {
        t.doc
            .path
            .as_deref()
            .is_some_and(|p| p.file_name() == path.file_name() && crate::notes::same_file(p, path))
    })?;
    Some(crate::views::document_index(app, i))
}

/// Changes a note: in its tab, saved if it was, or on disk.
fn change(
    app: &mut App,
    path: &Path,
    f: impl FnOnce(&mut nex_core::Document),
) -> Result<(), String> {
    let on_disk = |app: &mut App, f: &mut dyn FnMut(&mut nex_core::Document)| {
        let mut doc = crate::todo::load(path)?;
        f(&mut doc);
        crate::todo::save(app, path, &doc)?;
        // (its tasks have reminders)
        crate::todo::written(app, path, &doc);
        Ok(())
    };
    let mut f = Some(f);
    let mut f = move |doc: &mut nex_core::Document| {
        if let Some(f) = f.take() {
            f(doc);
        }
    };
    let Some(i) = tab_of(app, path) else {
        return on_disk(app, &mut f);
    };
    let tab = &app.tabs[i];
    if tab.view.read_only {
        return Err("the document is read-only".into());
    }
    let saved = !tab.doc.is_dirty() && !crate::saving::of_tab(app, i);
    let held = tab
        .doc
        .path
        .as_ref()
        .and_then(|p| app.watch.held(tab.id, p));
    let now = crate::app::file_stamp(path);
    if saved && held.is_some() && now.is_some() && held.as_ref() != Some(&now) {
        // another program changed the file, and the tab does not have that
        // yet: the note goes to the file, and the tab reads it again
        on_disk(app, &mut f)?;
        crate::file_watch::reload(app, i, false);
        return Ok(());
    }
    f(&mut app.tabs[i].doc);
    if saved {
        // (the note is in the document now: an error is no reason to add
        // it again)
        if let Err(e) = crate::notes::save_quietly(app, i) {
            app.dialogs.message(
                TITLE,
                format!(
                    "The note is in the open document \"{}\", which could not be saved:\n{e}",
                    path.display()
                ),
            );
        }
    }
    Ok(())
}

/// Adds the lines at the end of the document, a paragraph of its own; with
/// a time, an entry of a list ("- 16:05 Call Mia").
fn append(doc: &mut nex_core::Document, lines: &[&str], time: Option<&str>) {
    let n = doc.len_lines();
    let last = (0..n).rev().find(|&l| !doc.line_text(l).trim().is_empty());
    let mut new: Vec<String> = Vec::new();
    if let Some(l) = last {
        let text = doc.line_text(l);
        let listed = text.starts_with("- ") || text.starts_with("  ");
        if time.is_none() || !listed {
            new.push(String::new());
        }
    }
    for (i, line) in lines.iter().enumerate() {
        new.push(match time {
            Some(t) if i == 0 => format!("- {t} {line}"),
            Some(_) if !line.is_empty() => format!("  {line}"),
            _ => line.to_string(),
        });
    }
    // the file ends with a line ending
    new.push(String::new());
    crate::todo::scan::replace_lines(doc, last.map_or(0, |l| l + 1), n, &new);
}

// ----- the window ------------------------------------------------------------------

/// Once a frame of the main window.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    settings_window(app, ctx);
    let Some(state) = app.quick_note.state.clone() else {
        return;
    };
    if !lock(&state).open {
        // (a native window that is not asked for any more goes)
        return;
    }
    if !crate::os_window::native(ctx) {
        let mut open = true;
        crate::os_window::simple(ctx, "quick-note", TITLE, SIZE.x, &mut open, |ui| {
            body(ui, &mut lock(&state));
        });
        if !open {
            lock(&state).open = false;
        }
        return;
    }
    let size = SIZE;
    let mut builder = ViewportBuilder::default()
        .with_title(TITLE)
        .with_app_id("notepadex")
        .with_inner_size(size)
        .with_resizable(false)
        .with_minimize_button(false)
        .with_maximize_button(false)
        .with_taskbar(false)
        .with_always_on_top()
        // shown by itself, once it is painted: see crate::os_window
        .with_visible(false)
        .with_window_type(egui::X11WindowType::Dialog);
    if let Some(screen) = ctx.input(|i| i.viewport().monitor_size) {
        builder = builder.with_position(place(screen, size).to_pos2());
    }
    let id = viewport_id();
    if lock(&state).hidden {
        ctx.request_repaint_of(id);
        ctx.request_repaint_after(Duration::from_millis(50));
    }
    ctx.show_viewport_deferred(id, builder, move |ui, _| {
        window(ui, &mut lock(&state));
    });
}

/// Where the window goes on a screen: in the middle, above the centre.
fn place(screen: egui::Vec2, size: egui::Vec2) -> egui::Vec2 {
    egui::vec2((screen.x - size.x) / 2.0, screen.y * 0.22).max(egui::Vec2::ZERO)
}

/// The native window.
fn window(ui: &mut Ui, s: &mut State) {
    let ctx = ui.ctx().clone();
    crate::away::note_use(&ctx);
    let (close, focused) = ctx.input(|i| {
        let v = i.viewport();
        (v.close_requested(), v.focused == Some(true))
    });
    let fill = ui.visuals().window_fill;
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(fill).inner_margin(10))
        .show(ui, |ui| {
            crate::crash::area(ui, "quick note", |ui| body(ui, s))
        });
    s.focused |= focused;
    // a click elsewhere: nothing typed, nothing to keep on the screen
    let left = s.focused && !focused && !s.hidden && s.text.trim().is_empty() && s.error.is_none();
    if close || left {
        s.open = false;
    }
    if !s.open {
        if focused {
            front::give_back();
        }
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        ctx.request_repaint_of(ViewportId::ROOT);
    } else if std::mem::take(&mut s.hidden) {
        // (all this is done after the frame is painted)
        if let Some(pos) = front::place(SIZE, ctx.pixels_per_point()) {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
        }
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }
}

/// The field, where the note goes, and what will be made of it.
fn body(ui: &mut Ui, s: &mut State) {
    let id = Id::unique("quick_note_text");
    let has = ui.memory(|m| m.has_focus(id)) || s.focus;
    // taken before the field sees them
    let (enter, escape) = ui.input_mut(|i| {
        for (target, _, _, key) in Target::ALL {
            if i.consume_key(Modifiers::COMMAND, key) {
                s.target = target;
            }
        }
        (
            has && !i.modifiers.shift
                && (i.consume_key(Modifiers::NONE, Key::Enter)
                    || i.consume_key(Modifiers::COMMAND, Key::Enter)),
            i.consume_key(Modifiers::NONE, Key::Escape),
        )
    });
    let r = egui::ScrollArea::vertical()
        .max_height(84.0)
        .min_scrolled_height(84.0)
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut s.text)
                    .id(id)
                    .hint_text(match s.target {
                        Target::Tasks => "A task: Call Mia tomorrow 15:00",
                        _ => "A note",
                    })
                    .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
                    .desired_width(f32::INFINITY)
                    .desired_rows(5),
            )
        })
        .inner;
    crate::a11y::rename(&r, "Note");
    if std::mem::take(&mut s.focus) {
        r.request_focus();
    }
    if r.changed() {
        s.error = None;
    }
    let mut add = enter;
    ui.horizontal(|ui| {
        for (i, (target, _, label, _)) in Target::ALL.into_iter().enumerate() {
            let on = s.target == target;
            let r = ui
                .selectable_label(on, label)
                .on_hover_text(crate::shortcuts::shown(&format!("Ctrl+{}", i + 1)));
            if r.clicked() {
                s.target = target;
                s.focus = true;
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let ready = !s.text.trim().is_empty();
            add |= ui
                .add_enabled(ready, egui::Button::new("Add"))
                .on_hover_text("Enter")
                .clicked();
        });
    });
    // what is understood of a task, or what went wrong
    if let Some(e) = &s.error {
        ui.colored_label(ui.visuals().error_fg_color, crate::said!("Not added: {e}"));
    } else {
        let today = crate::todo::date::today();
        let quick = crate::todo::item::quick(s.text.lines().next().unwrap_or(""), today);
        let chips = crate::todo::draw::chips_job(&quick.meta, false, None, today, &s.theme);
        if s.target == Target::Tasks && !chips.is_empty() {
            ui.label(chips);
        } else {
            ui.weak("Enter adds it, Shift+Enter starts a new line, Escape closes");
        }
    }
    if add && !s.text.trim().is_empty() {
        s.add = true;
        s.open = false;
        ui.ctx().request_repaint_of(ViewportId::ROOT);
    }
    if escape {
        s.open = false;
    }
}

/// File > Quick Note Settings.
fn settings_window(app: &mut App, ctx: &egui::Context) {
    let Some(mut e) = app.quick_note.edit.take() else {
        return;
    };
    let status = app.quick_note.hotkey.as_ref();
    let status = status.map(|h| (h.asked.clone(), h.status.clone()));
    let mut open = true;
    let (mut save, mut cancel) = (false, false);
    crate::os_window::simple(
        ctx,
        "quick-note-settings",
        "Quick Note Settings",
        440.0,
        &mut open,
        |ui| {
            ui.checkbox(
                &mut e.s.enabled,
                "Open Quick Note with a shortcut that works in every program",
            );
            ui.add_enabled_ui(e.s.enabled, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    // (the Control key itself on a Mac: Cmd has its own box)
                    ui.checkbox(&mut e.keys.ctrl, "Ctrl");
                    ui.checkbox(&mut e.keys.alt, "Alt");
                    ui.checkbox(&mut e.keys.shift, "Shift");
                    ui.checkbox(&mut e.keys.win, WIN);
                    let r = egui::ComboBox::from_id_salt("quick_note_key")
                        .selected_text(e.keys.key.as_str())
                        .show_ui(ui, |ui| {
                            for name in key_names() {
                                ui.selectable_value(&mut e.keys.key, name.clone(), name);
                            }
                        });
                    crate::a11y::rename(&r.response, "Key");
                });
            });
            let keys = e.keys.to_string();
            let error = ui.visuals().error_fg_color;
            ui.horizontal_wrapped(|ui| {
                ui.add_space(20.0);
                if !e.s.enabled {
                    ui.weak("File > Quick Note and the tray icon's menu still open it.");
                    return;
                }
                if let Some(why) = e.keys.problem() {
                    ui.colored_label(error, why);
                    return;
                }
                // the keys that are in use, not those being chosen
                let known = status.as_ref().filter(|(asked, _)| {
                    asked.0 && Keys::parse(&asked.1).is_some_and(|k| k == e.keys)
                });
                match known.map(|k| &k.1) {
                    Some(Status::On) => ui.weak(crate::said!("{keys} works now.")),
                    Some(Status::OtherWindow) => ui.weak(format!(
                        "{keys} works now, through another NotepadEX window."
                    )),
                    Some(Status::Taken) => ui.colored_label(
                        error,
                        format!("Another program uses {keys}. Choose other keys."),
                    ),
                    Some(Status::Unsupported) => ui.colored_label(
                        error,
                        "This desktop (Wayland) does not let programs have such shortcuts.",
                    ),
                    _ => ui.weak(format!("No other program will get {keys} any more.")),
                };
            });
            ui.add_space(6.0);
            ui.checkbox(
                &mut e.s.time,
                "Write the time before a note in the daily note",
            );
            ui.checkbox(
                &mut e.stays,
                "Keep NotepadEX running in the tray when its window is closed",
            )
            .on_hover_text(
                "The shortcut works while NotepadEX is running. \
                 The same as Preferences > MISC. > \"Close to system tray\".",
            );
            ui.separator();
            ui.horizontal(|ui| {
                let fine = !e.s.enabled || e.keys.problem().is_none();
                save = ui.add_enabled(fine, egui::Button::new("Save")).clicked();
                cancel = ui.button("Cancel").clicked();
            });
        },
    );
    if save {
        let target = app.quick_note.settings().target;
        e.s.shortcut = e.keys.to_string();
        e.s.target = target;
        *app.quick_note.settings() = e.s;
        app.quick_note.store();
        crate::tray::set_on_close(app, e.stays);
        sync_hotkey(app, ctx);
        let status = app.quick_note.hotkey.as_ref().map(|h| &h.status);
        if matches!(status, Some(Status::Taken | Status::Unsupported)) {
            // it says so in the window
            run(app, ctx, CMD_SETTINGS);
        }
    } else if open && !cancel {
        app.quick_note.edit = Some(e);
    }
}

// ----- the program in front --------------------------------------------------------

/// The program that had the keyboard gets it back, and the window opens on
/// the screen with the pointer.
#[cfg(windows)]
mod front {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{HWND, POINT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetForegroundWindow, IsWindow, SetForegroundWindow,
    };

    static BEFORE: AtomicIsize = AtomicIsize::new(0);

    /// The shortcut was pressed: notes the window in front.
    pub fn remember() {
        // SAFETY: takes nothing.
        let window = unsafe { GetForegroundWindow() };
        BEFORE.store(window as isize, Ordering::Relaxed);
    }

    /// Called while a window of ours is in front, or Windows does not allow it.
    pub fn give_back() {
        let window = BEFORE.swap(0, Ordering::Relaxed) as HWND;
        // SAFETY: a window that is gone is not used.
        unsafe {
            if !window.is_null() && IsWindow(window) != 0 {
                SetForegroundWindow(window);
            }
        }
    }

    /// Where a window of `size` points goes, in points of a window that has
    /// `scale` pixels in a point.
    pub fn place(size: egui::Vec2, scale: f32) -> Option<egui::Pos2> {
        let mut at = POINT { x: 0, y: 0 };
        // SAFETY: the structures live through the calls, and cbSize is set.
        let work = unsafe {
            if GetCursorPos(&mut at) == 0 {
                return None;
            }
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
                return None;
            }
            info.rcWork
        };
        let screen = egui::vec2(
            (work.right - work.left) as f32,
            (work.bottom - work.top) as f32,
        );
        let origin = egui::vec2(work.left as f32, work.top as f32);
        let pixels = origin + super::place(screen, size * scale);
        Some((pixels / scale).to_pos2())
    }
}

#[cfg(not(windows))]
mod front {
    pub fn remember() {}

    pub fn give_back() {}

    pub fn place(_size: egui::Vec2, _scale: f32) -> Option<egui::Pos2> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_are_read_and_written() {
        for text in ["Ctrl+Alt+Shift+M", "Ctrl+F9", "Alt+Space", "F12"] {
            assert_eq!(Keys::parse(text).unwrap().to_string(), text);
        }
        let k = Keys::parse("shift + control + pageup").unwrap();
        assert_eq!(k.to_string(), "Ctrl+Shift+PageUp");
        for text in ["", "Ctrl+", "Ctrl+Foo", "Hyper+A", "M+Ctrl"] {
            assert_eq!(Keys::parse(text), None, "{text}");
        }
        assert_eq!(Keys::default().problem(), None);
        assert!(Keys::parse("Shift+M").unwrap().problem().is_some());
        assert_eq!(Keys::parse("F9").unwrap().problem(), None);
        assert_eq!(Keys::parse("Win+F").unwrap().problem(), None);
    }

    #[test]
    fn the_system_takes_every_key_offered() {
        for key in key_names() {
            let keys = Keys {
                key: key.clone(),
                ..Keys::default()
            };
            let hotkey = keys.spec().parse::<global_hotkey::hotkey::HotKey>();
            assert!(hotkey.is_ok(), "{key}: {hotkey:?}");
        }
    }

    #[test]
    fn settings_are_kept() {
        let s = Settings {
            enabled: false,
            shortcut: "Ctrl+F9".into(),
            target: Target::Tasks,
            time: false,
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
        assert_eq!(Settings::parse(""), Settings::default());
        let words: Vec<&str> = Target::ALL.iter().map(|t| t.1).collect();
        assert_eq!(words, Target::WORDS);
    }

    #[test]
    fn notes_go_to_the_end() {
        let add = |text: &str, lines: &[&str], time: Option<&str>| {
            let mut doc = nex_core::Document::from_bytes(text.as_bytes());
            append(&mut doc, lines, time);
            doc.text()
        };
        // the daily note as its template makes it
        let first = add("# Day\n\n## Notes\n\n", &["one", "two"], Some("09:05"));
        assert_eq!(first, "# Day\n\n## Notes\n\n- 09:05 one\n  two\n");
        assert_eq!(
            add(&first, &["three"], Some("10:00")),
            "# Day\n\n## Notes\n\n- 09:05 one\n  two\n- 10:00 three\n"
        );
        // no line break yet: those of the system
        let new = nex_core::Eol::platform_default().as_str();
        let own = format!("a{new}{new}b{new}");
        assert_eq!(add("", &["a", "", "b"], None), own);
        assert_eq!(add("a", &["b"], None), own);
        assert_eq!(add("a\r\n", &["b"], None), "a\r\n\r\nb\r\n");
        assert_eq!(add("a\n\n\n\n", &["b"], Some("08:00")), "a\n\n- 08:00 b\n");
    }
}
