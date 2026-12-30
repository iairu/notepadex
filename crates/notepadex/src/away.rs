//! Beyond Notepad++: File > Lock NotepadEX. While the user is away nothing
//! of the open files is seen, until the master password
//! ([`crate::master_password`]) is entered. It locks with a command
//! (`Ctrl+Shift+F12`) and after some minutes without a key or the mouse in
//! any window of NotepadEX.
//!
//! * A locked window draws the password field and nothing else: the frame
//!   of the main window ends in [`frame`]. So what is added to the program
//!   later is hidden too.
//! * What works without the user goes on: agents, tasks, saving, sessions,
//!   shared documents. These parts run in a second egui context that is
//!   never on a screen and has no input ([`backstage`]). Questions they ask
//!   wait for the user.
//! * What works outside the window: Quick Note does not open, and what was
//!   typed there is kept; reminders come without the text of the task; the
//!   Live Preview pauses; the MCP server refuses. Files with Automatic
//!   Saving are saved as it locks.
//! * Quitting is possible when the session keeps all unsaved text, which is
//!   encrypted. Else the window stays and says so.
//! * All windows of NotepadEX lock and unlock together. The one that has the
//!   keys again hands them to the others, encrypted so that only a window that
//!   had them before can read them ([`crate::vault::hand`]).
//!
//! Neither the keys nor the documents can be read in the memory of a locked
//! NotepadEX, nor in what the system writes of it to the swap file:
//!
//! * the keys are dropped ([`crate::vault::go_away`]). What is stored
//!   meanwhile has a key of its own, and agents, sync and shared documents go
//!   on with keys that open nothing else;
//! * documents are encrypted, unless something works on them ([`texts`]);
//! * all memory that is freed while it is locked is overwritten
//!   ([`crate::wiping`]).
//!
//! What is left: documents in use, the panels (search results, terminals, the
//! chat with an agent), language servers, and what NotepadEX freed before it
//! was locked. Desktop only.

use crate::agent::providers::Provider;
use crate::app::App;
use crate::crash::part;
use crate::vault::{self, Ring};
use egui::{Context, Event, Key, KeyboardShortcut, Modifiers, RichText, ViewportCommand};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

mod texts;

pub const CMD_LOCK: i32 = 905_520;
pub const TITLE: &str = "Lock NotepadEX";
pub const PALETTE_ENTRY: &str = "File: Lock NotepadEX";

pub fn default_key(id: i32) -> Option<KeyboardShortcut> {
    // (Ctrl+Alt with a letter types a character on many keyboards)
    let modifiers = Modifiers::CTRL | Modifiers::SHIFT;
    (id == CMD_LOCK).then(|| KeyboardShortcut::new(modifiers, Key::F12))
}

// ----- settings --------------------------------------------------------------------

const FILE: &str = "lock.ini";
pub const MAX_MINUTES: u32 = 24 * 60;

/// Set where the master password is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// It locks when nobody uses it.
    pub when_away: bool,
    pub minutes: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            when_away: true,
            minutes: 10,
        }
    }
}

impl Settings {
    fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            match key.trim() {
                "when_away" => s.when_away = value.trim() == "1",
                "minutes" => {
                    if let Ok(n) = value.trim().parse::<u32>() {
                        s.minutes = n.clamp(1, MAX_MINUTES);
                    }
                }
                _ => {}
            }
        }
        s
    }

    fn to_text(&self) -> String {
        let on = u8::from(self.when_away);
        format!("when_away={on}\nminutes={}\n", self.minutes)
    }

    /// The row in the window of the master password.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.when_away, "Lock after");
            let minutes = egui::DragValue::new(&mut self.minutes).range(1..=MAX_MINUTES);
            let r = ui.add_enabled(self.when_away, minutes);
            crate::a11y::rename(&r, "Minutes without use");
            ui.label(match self.minutes {
                1 => "minute without use",
                _ => "minutes without use",
            });
        });
    }
}

#[cfg(test)]
pub fn default_text() -> String {
    Settings::default().to_text()
}

// ----- state -----------------------------------------------------------------------

#[derive(Default)]
pub struct State {
    settings: Option<Settings>,
    lock: Option<Lock>,
    /// The command waits for a master password.
    pub wanted: bool,
}

struct Lock {
    check: vault::Check,
    password: String,
    error: Option<String>,
    /// Scrypt takes a second or more.
    work: Option<Receiver<Result<Ring, String>>>,
    /// What encrypts the documents; None while it does.
    texts: Option<texts::Texts>,
    /// The providers whose keys the agents still need.
    providers: Option<Vec<Provider>>,
    /// The password field, which remembers what was typed.
    field: Option<egui::Id>,
    forgot: bool,
    /// The window was to close, and there is text that would be lost.
    unsaved: bool,
    /// The password field has to get the keyboard: something that is hidden
    /// now may still have it.
    focus: bool,
    /// Where the parts draw that go on.
    backstage: Context,
}

impl Drop for Lock {
    fn drop(&mut self) {
        crate::encryption::wipe(&mut self.password);
    }
}

impl State {
    pub fn locked(&self) -> bool {
        self.lock.is_some()
    }

    pub fn settings(&mut self) -> &Settings {
        self.settings.get_or_insert_with(|| {
            let text = crate::settings_json::stores::read(FILE);
            Settings::parse(&text.unwrap_or_default())
        })
    }

    pub fn change(&mut self, s: Settings) {
        let _ = crate::settings_json::stores::write(FILE, &s.to_text());
        self.settings = Some(s);
    }

    /// `settings.json` changed them.
    pub fn reload_settings(&mut self) {
        self.settings = None;
    }

    /// The window was to close, and there is text that would be lost.
    pub fn stay(&mut self) {
        if let Some(lock) = &mut self.lock {
            lock.unsaved = true;
        }
    }
}

// ----- away or not -----------------------------------------------------------------

/// When a window of this process was used last, in milliseconds since 1970:
/// that clock goes on while the computer sleeps.
static USED: AtomicU64 = AtomicU64::new(0);
/// Written by the window in use, for the others.
const USED_FILE: &str = "last-used";
/// How often it is written, in milliseconds.
const TELL_EVERY: u64 = 15_000;

fn now_ms() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |d| d.as_millis() as u64)
}

/// Whether a person did something in the window of `ctx` this frame.
fn in_use(ctx: &Context) -> bool {
    ctx.input(|i| {
        i.events.iter().any(|e| {
            matches!(
                e,
                Event::Key { .. }
                    | Event::Text(_)
                    | Event::Paste(_)
                    | Event::Copy
                    | Event::Cut
                    | Event::Ime(_)
                    | Event::PointerMoved(_)
                    | Event::PointerButton { .. }
                    | Event::MouseWheel { .. }
                    | Event::Touch { .. }
                    | Event::WindowFocused(true)
            )
        })
    })
}

/// Called in every window other than the main one.
pub fn note_use(ctx: &Context) {
    if in_use(ctx) {
        USED.store(now_ms(), Relaxed);
    }
}

/// When a window of this process was used last, in milliseconds since 1970.
pub fn used_ms() -> u64 {
    USED.load(Relaxed)
}

/// Tests: as if nobody had used NotepadEX for `minutes`.
#[cfg(test)]
pub fn leave_alone(minutes: u64) {
    USED.store(now_ms() - minutes * 60_000, Relaxed);
}

/// Called before every pass, also while the main window is hidden
/// (`App::logic`).
pub fn poll(app: &mut App, ctx: &Context) {
    let now = now_ms();
    let used = in_use(ctx);
    if USED.load(Relaxed) == 0 {
        USED.store(now, Relaxed);
    }
    // before what is done now counts: this may be the first key after a
    // night in which the computer slept
    if !app.away.locked() && vault::entered() {
        look(app, ctx, now);
    }
    if used {
        USED.store(now, Relaxed);
    }
    if vault::entered() {
        tell_used(app);
    }
    if app.tray.hidden {
        // it has no frames, and is locked with the others all the same
        part("other windows", || crate::multiwindow::poll(app, ctx));
    }
}

fn look(app: &mut App, ctx: &Context, now: u64) {
    let s = app.away.settings();
    if !s.when_away {
        return;
    }
    let limit = u64::from(s.minutes) * 60_000;
    let mut idle = now.saturating_sub(USED.load(Relaxed));
    if idle >= limit {
        idle = idle.min(now.saturating_sub(used_elsewhere(app)));
    }
    if idle >= limit {
        if lock(app, ctx) {
            return;
        }
        // the master password was removed in another window
        USED.store(now, Relaxed);
        idle = 0;
    }
    ctx.request_repaint_after(Duration::from_millis(limit - idle + 50));
}

/// When another window was used last.
fn used_elsewhere(app: &App) -> u64 {
    let file = app.windows.dir().join(USED_FILE);
    let time = std::fs::metadata(file).and_then(|m| m.modified()).ok();
    time.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

/// Says to the other windows that this one is in use.
fn tell_used(app: &App) {
    static TOLD: AtomicU64 = AtomicU64::new(0);
    let used = USED.load(Relaxed);
    if used.saturating_sub(TOLD.load(Relaxed)) < TELL_EVERY {
        return;
    }
    TOLD.store(used, Relaxed);
    let dir = app.windows.dir().to_path_buf();
    crate::workers::run(move || {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(USED_FILE), "");
    });
}

// ----- locking ---------------------------------------------------------------------

/// File > Lock NotepadEX: all windows. Without a master password it is set
/// first.
pub fn run(app: &mut App, ctx: &Context) {
    if lock(app, ctx) {
        crate::multiwindow::tell_others(app, |_| serde_json::json!({ "kind": "lock" }));
    } else {
        app.away.wanted = true;
        app.master_password.open();
    }
}

/// Locks this window. False when there is no master password to unlock it
/// with, or it was not entered in this run.
pub fn lock(app: &mut App, ctx: &Context) -> bool {
    if app.away.locked() {
        return true;
    }
    if vault::master() != vault::Master::Open {
        return false;
    }
    app.away.wanted = false;
    // what saves itself does not wait for the user to come back
    crate::autosave::before_exit(app);
    app.dictation.stop();
    app.live_page.pause();
    crate::quick_note::put_away(app);
    if app.palette.open {
        app.palette.close();
    }
    wipe_what_is_freed(true);
    crate::integrations::lock_changed(app, ctx, true);
    let Some((check, keys)) = vault::go_away() else {
        // (another window removed the master password just now)
        wipe_what_is_freed(false);
        crate::integrations::lock_changed(app, ctx, false);
        return false;
    };
    crate::collab::channels::lock_changed(app, true);
    // (documents are encrypted once their session is stored)
    crate::session::hurry(app);
    let backstage = Context::default();
    backstage.set_fonts(app.font_definitions());
    backstage.set_global_style(ctx.global_style());
    let screen = ctx.clone();
    backstage.set_request_repaint_callback(move |info| {
        // nobody watches: what moves need not move smoothly
        screen.request_repaint_after(info.delay.max(Duration::from_millis(100)));
    });
    app.away.lock = Some(Lock {
        check,
        password: String::new(),
        error: None,
        work: None,
        texts: Some(texts::Texts::new(keys)),
        providers: None,
        field: None,
        forgot: false,
        unsaved: false,
        focus: true,
        backstage,
    });
    crate::todo::reminders::lock_changed(app, ctx);
    crate::os_window::forget_open();
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    // the picture of a minimized window in the taskbar, and the one a
    // hidden window comes back with
    ctx.send_viewport_cmd_to(
        egui::ViewportId::ROOT,
        ViewportCommand::RequestPaintWhileHidden,
    );
    ctx.request_repaint_of(egui::ViewportId::ROOT);
    true
}

fn wipe_what_is_freed(on: bool) {
    nex_core::wipe_dropped_texts(on);
    crate::wiping::wipe_freed(on);
}

/// False when the documents cannot be opened: it stays locked.
fn unlock(app: &mut App, ctx: &Context, ring: Ring) -> bool {
    let Some(lock) = &app.away.lock else {
        return true;
    };
    let keys = lock.check.texts(&ring);
    if !keys.is_some_and(|keys| texts::open(app, keys)) {
        if let Some(lock) = &mut app.away.lock {
            lock.error = Some(NOT_OPENED.into());
        }
        return false;
    }
    if let Some(field) = app.away.lock.take().and_then(|l| l.field) {
        // (Undo in the field would bring the password back)
        ctx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(field));
    }
    vault::come_back(ring);
    crate::agent::secrets::lock_changed(None);
    crate::collab::channels::lock_changed(app, false);
    crate::integrations::lock_changed(app, ctx, false);
    app.clipper.reload_settings();
    wipe_what_is_freed(false);
    USED.store(now_ms(), Relaxed);
    crate::os_window::forget_open();
    crate::os_window::show_covered();
    app.live_page.resume();
    crate::todo::reminders::lock_changed(app, ctx);
    if !app.tabs.is_empty() {
        app.tab().view.focus = true;
    }
    ctx.request_repaint();
    true
}

const NOT_OPENED: &str = "The documents in memory are damaged and could not be opened. Quit and \
                          start NotepadEX again: your files and the stored session have them.";

/// Another window was locked.
pub fn lock_asked(app: &mut App, ctx: &Context) {
    lock(app, ctx);
}

/// Another window was unlocked, and hands over the `keys`. `token` is the
/// secret of this window.
pub fn unlock_asked(app: &mut App, ctx: &Context, keys: &str, token: &str) {
    let lock = app.away.lock.as_ref();
    if let Some(ring) = lock.and_then(|l| l.check.handed(token, keys)) {
        unlock(app, ctx, ring);
    }
}

/// The right password was entered in this window.
fn unlock_all(app: &mut App, ctx: &Context, ring: Ring) {
    let others = ring.clone();
    if unlock(app, ctx, ring) {
        crate::multiwindow::tell_others(app, move |token| {
            // `word` is for windows of an earlier version
            serde_json::json!({
                "kind": "unlock",
                "word": vault::word(&others, token),
                "keys": vault::hand(&others, token),
            })
        });
    }
}

// ----- the frame of a locked window --------------------------------------------------

/// Every frame, after other windows were heard and before anything is
/// drawn. True while it is locked: the frame is over then.
pub fn frame(app: &mut App, ui: &mut egui::Ui, close_requested: bool) -> bool {
    if !app.away.locked() {
        return false;
    }
    let ctx = ui.ctx().clone();
    // (those of plugins)
    crate::os_window::cover_others();
    backstage(app, &ctx);
    crate::config::Config::autosave(app, &ctx, close_requested);
    encrypt(app, &ctx);
    if let Some(ring) = finished(app) {
        unlock_all(app, &ctx, ring);
    }
    app.lock_bar(ui);
    if let Some(lock) = &mut app.away.lock {
        let fill = app.theme.bg;
        let quit = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(fill))
            .show(ui, |ui| lock.ui(ui))
            .inner;
        if quit {
            // not to the system tray
            app.tray.quitting = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
    app.update_title(&ctx);
    true
}

/// Keeps in memory only what the parts that go on still need.
fn encrypt(app: &mut App, ctx: &Context) {
    let used = providers(app);
    let Some(lock) = &mut app.away.lock else {
        return;
    };
    if lock.providers.as_ref() != Some(&used) {
        crate::agent::secrets::lock_changed(Some(&used));
        lock.providers = Some(used);
    }
    if let Some(mut texts) = lock.texts.take() {
        texts.frame(app, ctx);
        if let Some(lock) = &mut app.away.lock {
            lock.texts = Some(texts);
        }
    }
}

/// The providers that agents and Search by Meaning ask while it is locked.
fn providers(app: &mut App) -> Vec<Provider> {
    let agent = app.agent.at_work().then_some(app.agent.settings.provider);
    let search = match app.semantic.in_use().is_empty() {
        true => None,
        false => app.semantic.settings().host.provider(),
    };
    agent.into_iter().chain(search).collect()
}

/// Gives the parts that work without the user their frame. What they draw is
/// thrown away, and so are the texts and links they hand to the system.
fn backstage(app: &mut App, ctx: &Context) {
    let Some(lock) = &app.away.lock else { return };
    let back = lock.backstage.clone();
    let mut raw = egui::RawInput {
        time: Some(ctx.input(|i| i.time)),
        screen_rect: Some(ctx.content_rect()),
        focused: false,
        ..Default::default()
    };
    raw.viewports.entry(raw.viewport_id).or_default().focused = Some(false);
    let mut out = back.run_ui(raw, |ui| work(app, ui.ctx()));
    out.textures_delta.clear();
    for command in out.viewport_output.into_values().flat_map(|v| v.commands) {
        // the last save or sync before the window closes is done, or an
        // agent has a question
        if matches!(
            command,
            ViewportCommand::Close | ViewportCommand::RequestUserAttention(_)
        ) {
            ctx.send_viewport_cmd(command);
        }
    }
}

/// None of these may load a picture: it would belong to the other context.
fn work(app: &mut App, ctx: &Context) {
    app.syntax.receive();
    part("saving", || crate::saving::frame(app, ctx));
    part("autosave", || crate::autosave::frame(app, ctx));
    part("monitoring", || crate::monitor::frame(app, ctx));
    part("mcp", || crate::mcp::frame(app, ctx));
    part("agent", || crate::agent::frame(app, ctx));
    part("clipper", || crate::clipper::frame(app, ctx));
    part("opening", || crate::opening::frame(app, ctx));
    part("file_watch", || crate::file_watch::frame(app, ctx));
    part("find_ops", || crate::find_ops::frame(app, ctx));
    part("replace_files", || crate::replace_files::frame(app, ctx));
    part("huge_view", || crate::huge_view::frame(app, ctx));
    part("tasks", || crate::tasks::frame(app, ctx));
    part("test_explorer", || crate::test_explorer::frame(app, ctx));
    part("profiler", || crate::profiler::frame(app, ctx));
    part("repl", || crate::repl::frame(app, ctx));
    part("database", || crate::database::frame(app, ctx));
    part("scripts", || crate::scripts::frame(app, ctx));
    part("http_client", || crate::http_client::frame(app, ctx));
    part("notes", || crate::notes::frame(app, ctx));
    part("convert_ui", || crate::convert_ui::frame(app, ctx));
    part("publish", || crate::publish::frame(app, ctx));
    part("sftp", || crate::sftp::frame(app, ctx));
    part("devcontainer", || crate::devcontainer::frame(app, ctx));
    part("helpers", || crate::helpers::frame(app, ctx));
    part("low_memory", || crate::low_memory::frame(app, ctx));
    part("sleep", || crate::sleep::frame(app, ctx));
    part("semantic", || crate::semantic::frame(app, ctx));
    part("collab", || crate::collab::frame(app, ctx));
    part("dictation", || crate::dictation::frame(app, ctx));
    part("note_audio", || crate::note_audio::frame(app, ctx));
    part("offline", || crate::offline::frame(app, ctx));
    part("lsp", || crate::lsp::frame(app, ctx));
    part("update", || crate::update::frame(app, ctx));
    part("cloud", || crate::cloud::poll(app, ctx));
    part("backup", || crate::backup::auto::work(app, ctx));
    part("debugger", || crate::debugger::frame(app, ctx));
}

/// The keys, once the right password was entered.
fn finished(app: &mut App) -> Option<Ring> {
    let lock = app.away.lock.as_mut()?;
    let work = lock.work.as_ref()?;
    let result = match work.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err("It did not work.".into()),
    };
    lock.work = None;
    lock.focus = true;
    match result {
        Ok(ring) => {
            lock.error = None;
            Some(ring)
        }
        Err(e) => {
            lock.error = Some(e);
            None
        }
    }
}

impl Lock {
    fn start(&mut self, ctx: &Context) {
        if self.password.is_empty() || self.work.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (check, ctx) = (self.check.clone(), ctx.clone());
        let mut password = std::mem::take(&mut self.password);
        let work = move || {
            let result = check.passes(&password);
            crate::encryption::wipe(&mut password);
            let _ = tx.send(result);
            ctx.request_repaint();
        };
        let thread = std::thread::Builder::new().name("master password".into());
        match thread.spawn(work) {
            Ok(_) => {
                self.work = Some(rx);
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// True when the user wants to quit.
    fn ui(&mut self, ui: &mut egui::Ui) -> bool {
        const WIDTH: f32 = 340.0;
        let all = ui.max_rect();
        let width = WIDTH.min(all.width() - 20.0);
        let top = all.top() + (all.height() * 0.5 - 120.0).max(10.0);
        let place = egui::Rect::from_min_max(
            egui::pos2(all.center().x - width / 2.0, top),
            egui::pos2(all.center().x + width / 2.0, all.bottom()),
        );
        let mut quit = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
            ui.heading("NotepadEX is locked");
            ui.add_space(6.0);
            ui.label("Enter your master password to go on.");
            ui.add_space(12.0);
            self.field(ui);
            ui.add_space(6.0);
            if self.work.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("This takes a few seconds...");
                });
            } else if let Some(e) = &self.error {
                let text = RichText::new(e).color(ui.visuals().error_fg_color);
                ui.add(egui::Label::new(text).wrap());
            }
            if self.unsaved {
                ui.add_space(6.0);
                let text = "NotepadEX stays open: there are unsaved changes that it cannot keep \
                            for the next start. Unlock it to save them.";
                ui.add(egui::Label::new(text).wrap());
            }
            ui.add_space(6.0);
            if ui.link("Forgot the password?").clicked() {
                self.forgot = !self.forgot;
            }
            if self.forgot {
                ui.add_space(4.0);
                let text = "NotepadEX cannot recover it. Quit and start NotepadEX again: there \
                            you can start over without the password. Your own files are not \
                            affected, but unsaved text cannot be opened any more.";
                ui.add(egui::Label::new(text).wrap());
                ui.add_space(4.0);
                quit = ui.button("Quit").clicked();
            }
        });
        quit
    }

    fn field(&mut self, ui: &mut egui::Ui) {
        let mut go = false;
        ui.add_enabled_ui(self.work.is_none(), |ui| {
            ui.horizontal(|ui| {
                let field = egui::TextEdit::singleline(&mut self.password)
                    .password(true)
                    .hint_text("Password")
                    .desired_width(ui.available_width() - 80.0);
                let field = ui.add(field);
                crate::a11y::rename(&field, "Password");
                self.field = Some(field.id);
                go = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                // who comes back only has to type
                if field.has_focus() {
                    self.focus = false;
                } else if !go && (self.focus || ui.memory(|m| m.focused().is_none())) {
                    field.request_focus();
                }
                go |= ui.button("Unlock").clicked();
            });
        });
        if go {
            self.start(ui.ctx());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        assert_eq!(Settings::parse(""), Settings::default());
        let s = Settings {
            when_away: false,
            minutes: 45,
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
        assert_eq!(Settings::parse("minutes=0").minutes, 1);
        assert_eq!(Settings::parse("minutes=99999").minutes, MAX_MINUTES);
        assert_eq!(Settings::parse("minutes=x"), Settings::default());
    }
}
