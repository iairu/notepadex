//! Screen sharing (crate nex_screen) in the session or the channel: showing
//! one's own screen, and a window with that of somebody else.
//!
//! What is sent goes past the interface, as the voices do. The desktop app
//! takes the pictures on a thread of its own (screen/desktop.rs); in the web
//! app the browser asks which screen, window or tab it is and hands them
//! over (screen/web.rs). Nothing is taken while nobody looks.

#[cfg_attr(not(target_arch = "wasm32"), path = "screen/desktop.rs")]
#[cfg_attr(target_arch = "wasm32", path = "screen/web.rs")]
mod system;
mod watch;

pub use watch::{again, event, tiles};

use super::call::{sentence, Place};
use crate::app::App;
use egui::RichText;
use nex_collab::wire::{self, PersonId, ScreenInfo, Tile};
use nex_collab::{Cue, Pace, VoiceLine};
use nex_screen::{Cutter, Frame};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use web_time::Instant;

// both sides cut screens in the same way
const _: () = assert!(
    nex_screen::TILE == wire::TILE as usize
        && nex_screen::MAX_SIDE == wire::MAX_SIDE as usize
        && nex_screen::MAX_PIXELS == wire::MAX_PIXELS as usize
        && nex_screen::MAX_TILE == wire::MAX_TILE
);

/// Squares are put together to messages of about this size.
const MESSAGE: usize = 32 << 10;
/// So often a picture is taken while something moves...
const MOVING: Duration = Duration::from_millis(100);
/// ...and when nothing did for a while.
const STILL: Duration = Duration::from_millis(250);
const CALM: Duration = Duration::from_secs(2);
/// A picture may take this part of the time at the most.
const SHARE: u32 = 3;
/// The first picture is taken after so many frames of NotepadEX, and so
/// long after them: they are on the screen by then.
const FRAMES: u32 = 3;
const DRAWN: Duration = Duration::from_millis(100);

const WARNING: &str = "Everything on the screen is seen by those who look at it: messages that \
                       pop up, other windows. NotepadEX hides the passwords and keys it finds in its \
                       own windows, but it can miss one.";

/// What the interface and the part that takes the pictures both know.
#[derive(Default)]
struct Shared {
    /// It is over; nothing may be shown any more.
    over: bool,
    /// NotepadEX hides what others must not see since then, so pictures can
    /// be taken.
    hidden: Option<Instant>,
    /// The others can see it.
    shown: bool,
    /// Somebody looks at it.
    watched: bool,
    /// Why it ended by itself; nothing when the user wanted it.
    ended: Option<String>,
}

/// One's own screen while it is shown.
struct Mine {
    place: Place,
    line: VoiceLine,
    shared: Arc<Mutex<Shared>>,
    /// The frames NotepadEX drew since it was started.
    frames: u32,
    _source: system::Source,
}

impl Drop for Mine {
    fn drop(&mut self) {
        end(&self.shared, &self.line, None);
        self.line.cues(None);
    }
}

/// Nothing is shown any more.
fn end(shared: &Mutex<Shared>, line: &VoiceLine, why: Option<String>) {
    let mut s = shared.lock().unwrap();
    if !std::mem::replace(&mut s.over, true) {
        s.shown = false;
        s.ended = why;
        line.set_screen(None);
    }
}

#[derive(Default)]
pub struct Screens {
    mine: Option<Mine>,
    watch: watch::Watch,
    choice: Option<Choice>,
    problem: String,
}

/// Which screen is to be shown, and to whom.
struct Choice {
    place: Place,
    found: system::Found,
    chosen: usize,
}

impl Screens {
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub fn has_picture(&self) -> bool {
        self.watch.has_picture()
    }
}

pub enum Action {
    /// Asks which screen, and shows it.
    Share,
    Stop,
    Watch(PersonId),
    Leave,
}

impl Screens {
    /// From before the first picture until it is over.
    pub fn is_on(&self) -> bool {
        self.mine.is_some()
    }
}

pub fn act(app: &mut App, ctx: &egui::Context, place: Place, action: Action) {
    match action {
        Action::Share => share(app, ctx, place),
        Action::Stop => stop(app),
        Action::Watch(who) => watch::open(app, place, who),
        Action::Leave => watch::close(app),
    }
}

/// Shows the screen to those in the channel, or else the session.
pub fn share_here(app: &mut App, ctx: &egui::Context) {
    if let Some(place) = super::call::here(app) {
        share(app, ctx, place);
    }
}

fn share(app: &mut App, ctx: &egui::Context, place: Place) {
    let s = &mut app.collab.screens;
    s.problem.clear();
    if s.mine.is_some() {
        return;
    }
    if crate::platform::IS_WEB {
        // (the browser asks)
        return begin(app, ctx, place, String::new());
    }
    s.choice = Some(Choice {
        place,
        found: system::find(ctx),
        chosen: 0,
    });
}

fn begin(app: &mut App, ctx: &egui::Context, place: Place, screen: String) {
    let Some(line) = place.line(app) else {
        return;
    };
    let shared = Arc::<Mutex<Shared>>::default();
    let sender = Sender {
        line: line.clone(),
        shared: shared.clone(),
        wake: super::wake(ctx),
        cutter: None,
        id: 0,
        pace: Pace::default(),
        wanted: false,
        changed: Instant::now(),
    };
    match system::Source::start(sender, screen) {
        Ok(source) => {
            app.collab.screens.mine = Some(Mine {
                place,
                line,
                shared,
                frames: 0,
                _source: source,
            });
        }
        Err(e) => app.collab.screens.problem = sentence(e),
    }
}

/// Shows it no longer.
pub fn stop(app: &mut App) {
    app.collab.screens.mine = None;
}

/// Too many show theirs already.
fn refused(app: &mut App, ctx: &egui::Context) {
    if app.collab.screens.mine.take().is_some() {
        let why = "Four people show their screens already, and there cannot be more";
        app.collab.screens.problem = format!("{why}.");
        app.notify(ctx, why);
    }
}

/// Once a frame.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let place = app.collab.screens.mine.as_ref().map(|m| m.place);
    if place.is_some_and(|p| p.is_gone(app)) {
        stop(app);
    }
    let s = &mut app.collab.screens;
    if let Some(m) = s.mine.as_mut().filter(|m| m.frames < FRAMES) {
        m.frames += 1;
        if m.frames == FRAMES {
            m.shared.lock().unwrap().hidden = Some(Instant::now());
        }
        ctx.request_repaint();
    }
    let ended = s.mine.as_ref().and_then(|m| {
        let s = m.shared.lock().unwrap();
        s.over.then(|| s.ended.clone().unwrap_or_default())
    });
    if let Some(why) = ended {
        s.mine = None;
        if why.is_empty() {
            app.notify(ctx, "Your screen is no longer shown");
        } else {
            let why = sentence(why);
            s.problem = format!("{why}.");
            app.notify(ctx, format!("Your screen cannot be shown: {why}"));
        }
    }
    choose(app, ctx);
    watch::window(app, ctx);
}

/// Asks which screen to show.
fn choose(app: &mut App, ctx: &egui::Context) {
    let place = app.collab.screens.choice.as_ref().map(|c| c.place);
    let Some(place) = place else {
        return;
    };
    let title = place.title(app);
    let gone = place.is_gone(app);
    let Some(c) = &mut app.collab.screens.choice else {
        return;
    };
    let mut open = !gone;
    let mut go = false;
    let mut cancel = false;
    let found = c.found.look();
    crate::os_window::simple(
        ctx,
        "share-screen",
        "Share Screen",
        420.0,
        &mut open,
        |ui| {
            match &found {
                None => {
                    ui.weak("Looking for the screens…");
                }
                Some(Err(why)) => {
                    let text = format!("{}.", sentence(why.clone()));
                    let red = ui.visuals().error_fg_color;
                    ui.add(egui::Label::new(RichText::new(text).color(red)).wrap());
                }
                Some(Ok(all)) => {
                    for (i, s) in all.iter().enumerate() {
                        ui.radio_value(&mut c.chosen, i, &s.name);
                    }
                    ui.add_space(6.0);
                    let to = format!("It is shown to everybody in {title}.");
                    ui.add(egui::Label::new(to).wrap());
                    let warning = RichText::new(WARNING).color(ui.visuals().warn_fg_color);
                    ui.add(egui::Label::new(warning).wrap());
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ready = matches!(&found, Some(Ok(all)) if c.chosen < all.len());
                if ui
                    .add_enabled(ready, egui::Button::new("Share Screen"))
                    .clicked()
                {
                    go = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        },
    );
    if go {
        let screen = match found {
            Some(Ok(all)) => all.into_iter().nth(c.chosen),
            _ => None,
        };
        app.collab.screens.choice = None;
        if let Some(s) = screen {
            begin(app, ctx, place, s.id);
        }
    } else if cancel || !open {
        app.collab.screens.choice = None;
    }
}

pub fn status_text(app: &App) -> Option<(String, String)> {
    let mine = app.collab.screens.mine.as_ref()?;
    let s = mine.shared.lock().unwrap();
    s.shown.then(|| ("Your screen is shown".into(), "🖥".into()))
}

/// The buttons for the screen in `place`, and what they do.
pub fn bar(app: &App, ui: &mut egui::Ui, place: Place, act: &mut dyn FnMut(Action)) {
    let s = &app.collab.screens;
    let Some(session) = place.session(app) else {
        return;
    };
    let mine = s.mine.as_ref().filter(|m| m.place == place);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Screen").strong());
        match mine {
            None => ui.weak("yours is not shown"),
            Some(m) => {
                let s = m.shared.lock().unwrap();
                ui.weak(match (s.shown, s.watched) {
                    (false, _) => "waiting for the first picture…",
                    (_, true) => "somebody looks at yours",
                    _ => "yours is shown, nobody looks at it now",
                })
            }
        };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if mine.is_some() {
                if ui.button("Stop Sharing Screen").clicked() {
                    act(Action::Stop);
                }
                return;
            }
            let free = session.is_live() && s.mine.is_none() && s.choice.is_none();
            let b = ui.add_enabled(free, egui::Button::new("Share Screen…"));
            if b.on_hover_text(WARNING).clicked() {
                act(Action::Share);
            }
        });
    });
    if !s.problem.is_empty() {
        let text = RichText::new(&s.problem).color(ui.visuals().error_fg_color);
        ui.add(egui::Label::new(text).wrap());
    }
}

/// Below a person's name: that they show their screen, and a button to look
/// at it.
pub fn offer(
    app: &App,
    ui: &mut egui::Ui,
    place: Place,
    who: PersonId,
    screen: Option<ScreenInfo>,
    act: &mut dyn FnMut(Action),
) {
    if screen.is_none() {
        return;
    }
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        ui.label("shows a screen");
        if app.collab.screens.watch.is_of(place, who) {
            if ui.button("Stop Watching").clicked() {
                act(Action::Leave);
            }
        } else if ui.button("Watch").clicked() {
            act(Action::Watch(who));
        }
    });
}

/// Makes messages of the pictures, as many as the way to the others takes.
struct Sender {
    line: VoiceLine,
    shared: Arc<Mutex<Shared>>,
    wake: nex_collab::Wake,
    cutter: Option<Cutter>,
    /// The number the screen has with the others.
    id: u32,
    pace: Pace,
    wanted: bool,
    /// When something on it changed last.
    changed: Instant,
}

impl Sender {
    #[cfg(not(target_arch = "wasm32"))]
    fn is_over(&self) -> bool {
        self.shared.lock().unwrap().over
    }

    fn cue(&mut self, cue: Cue) {
        match cue {
            Cue::Wanted(yes) => {
                self.wanted = yes;
                self.changed = Instant::now();
                let mut s = self.shared.lock().unwrap();
                if s.watched != yes {
                    s.watched = yes;
                    (self.wake)();
                }
            }
            Cue::Took => self.pace.arrived(),
            Cue::Again => {
                self.pace = Pace::default();
                if let Some(c) = &mut self.cutter {
                    c.again();
                }
            }
        }
    }

    /// Whether pictures may be taken yet.
    fn may_look(&self) -> bool {
        let s = self.shared.lock().unwrap();
        !s.over && s.hidden.is_some_and(|t| t.elapsed() >= DRAWN)
    }

    /// Whether a picture is of use now: somebody looks, and the way is
    /// free. The first one tells the others how large it is.
    fn needs_picture(&self) -> bool {
        self.cutter.is_none() || self.wanted && self.pace.room() > 0
    }

    /// How long after the last picture, which took `cost`, comes the next.
    fn pause(&self, cost: Duration) -> Duration {
        let calm = self.changed.elapsed() > CALM;
        (if calm { STILL } else { MOVING }).max(cost * SHARE)
    }

    fn picture(&mut self, f: Frame) {
        let size = (f.width, f.height);
        if let Some(c) = self.cutter.as_mut().filter(|c| c.size() == size) {
            if c.look(f) {
                self.changed = Instant::now();
            }
            return;
        }
        // the first one, or a screen of another size: a new one for all
        static NEXT: AtomicU32 = AtomicU32::new(1);
        self.id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.cutter = Some(Cutter::new(f));
        self.changed = Instant::now();
        let mut s = self.shared.lock().unwrap();
        // (a screen that was stopped meanwhile stays so)
        if !s.over {
            s.shown = true;
            self.line.set_screen(Some(ScreenInfo {
                id: self.id,
                width: size.0 as u32,
                height: size.1 as u32,
            }));
            (self.wake)();
        }
    }

    /// Sends what the others need, for about as long as `most`.
    fn push(&mut self, most: Duration) {
        let start = Instant::now();
        while self.wanted && start.elapsed() < most {
            let room = self.pace.room().min(MESSAGE);
            let Some(cutter) = self.cutter.as_mut().filter(|_| room > 0) else {
                return;
            };
            let tiles: Vec<Tile> = cutter
                .next(room)
                .into_iter()
                .map(|(at, data)| Tile { at, data })
                .collect();
            if tiles.is_empty() {
                return;
            }
            self.pace.sent(tiles.iter().map(|t| t.data.len()).sum());
            self.line.show(self.id, tiles);
        }
    }

    fn fail(&self, why: String) {
        end(&self.shared, &self.line, Some(why));
        (self.wake)();
    }
}
