//! The shared terminal. The one who shares starts a shell for it, which
//! runs on their computer and is in their Terminal panel like any other;
//! the others see it in a panel of their own, and type in it while they
//! are let. It is taken back with a click, and with the session.

use crate::app::App;
use crate::dock::Place;
use crate::terminal::{shared_focus_id, Act, Pane, Session as Shell, CMD_TERMINAL_FIND};
use egui::Ui;
#[cfg(not(target_arch = "wasm32"))]
pub use native::*;
use nex_collab::wire::TerminalInfo;

pub const TITLE: &str = "Shared Terminal";
/// Its name in the docking manager.
const DOCK_KEY: &str = "shared_terminal";

/// The terminal of the one who shares, for the others.
#[derive(Default)]
pub struct Theirs {
    pane: Option<Pane>,
    /// Which one it is.
    id: u32,
    /// The panel is shown.
    pub open: bool,
    focus: bool,
    /// Asked for what is on it, over the connection there is now.
    asked: bool,
}

impl Theirs {
    /// The connection is another one.
    pub fn lost(&mut self) {
        self.asked = false;
    }
}

/// Shows or hides the panel.
pub fn toggle(app: &mut App) {
    let t = &mut app.collab.theirs;
    t.open = !t.open;
    t.focus = t.open;
    if !t.open {
        app.tab().view.focus = true;
    }
}

/// The name of the one who shares.
fn owner(app: &App) -> String {
    let s = app.collab.session.as_ref();
    let host = s.and_then(|s| s.people.values().find(|p| p.info.host));
    host.map_or_else(|| "The other".into(), |p| p.info.name.clone())
}

/// A terminal is shared by somebody else, changed, or is taken back.
pub fn changed(app: &mut App, ctx: &egui::Context) {
    let info = app.collab.session.as_ref().and_then(|s| s.terminal());
    let Some(info) = info.cloned() else {
        if app.collab.theirs.pane.is_some() {
            app.collab.theirs = Theirs::default();
            app.tab().view.focus = true;
            app.notify(ctx, "The terminal is no longer shared");
        }
        return;
    };
    let t = &mut app.collab.theirs;
    let TerminalInfo { rows, cols, .. } = info;
    match &mut t.pane {
        Some(p) if t.id == info.id => {
            let size = p.session.size();
            p.session
                .resize(crate::terminal::Size { rows, cols, ..size });
        }
        _ => {
            t.pane = Some(Pane::new(
                Shell::elsewhere(info.name.clone(), rows, cols),
                None,
            ));
            (t.id, t.open, t.asked) = (info.id, true, false);
            let who = owner(app);
            app.notify(ctx, format!("{who} shares a terminal with you"));
        }
    }
    if !std::mem::replace(&mut app.collab.theirs.asked, true) {
        if let Some(s) = &app.collab.session {
            s.watch_terminal();
        }
    }
}

/// The shared terminal writes something.
pub fn output(app: &mut App, bytes: &[u8]) {
    if let Some(p) = &mut app.collab.theirs.pane {
        p.session.show(bytes);
    }
}

/// The panel of the others.
pub fn ui(app: &mut App, ui: &mut Ui) {
    if !app.collab.theirs.open || app.collab.theirs.pane.is_none() {
        return;
    }
    let ctx = ui.ctx().clone();
    let t = app.theme;
    let who = owner(app);
    let types = app.collab.session.as_ref().is_some_and(|s| s.can_type());
    let place = app.panels.dock.place(DOCK_KEY, Place::Bottom);
    let mut dock = std::mem::take(&mut app.panels.dock);
    let mut hide = false;
    let mut acts = Vec::new();
    let theirs = &mut app.collab.theirs;
    dock.show(ui, DOCK_KEY, place, 260.0, t.bg, |ui, dock| {
        let Some(pane) = &mut theirs.pane else {
            return;
        };
        let title = if types {
            format!("{TITLE} - what you type runs on the computer of {who}")
        } else {
            format!("{TITLE} - {who}: {} (only watching)", pane.session.title())
        };
        hide = dock.caption(ui, DOCK_KEY, &title, place, &t).close;
        if std::mem::take(&mut theirs.focus) {
            ui.memory_mut(|m| m.request_focus(shared_focus_id()));
        }
        let body = ui.available_rect_before_wrap();
        // the panel keeps its size
        ui.allocate_rect(body, egui::Sense::hover());
        acts = pane.ui(ui, body, true, shared_focus_id(), &t, &[]).1;
    });
    app.panels.dock = dock;
    for act in acts {
        match act {
            Act::Activate => app.collab.theirs.focus = true,
            Act::OpenUrl(url) => crate::netpath::open_link(&ctx, &url),
            Act::Run(CMD_TERMINAL_FIND) => {
                if let Some(p) = &mut app.collab.theirs.pane {
                    p.open_find(&ctx);
                }
            }
            // nothing of it is on this computer
            _ => {}
        }
        ctx.request_repaint();
    }
    let typed = match &mut app.collab.theirs.pane {
        Some(p) => p.session.take_typed(),
        None => Vec::new(),
    };
    if !typed.is_empty() {
        match &app.collab.session {
            Some(s) if types => s.type_in_terminal(&typed),
            _ => app.notify(
                &ctx,
                format!("{who} does not let others type at the moment"),
            ),
        }
    }
    if hide {
        app.collab.theirs.open = false;
        app.tab().view.focus = true;
    }
}

/// The side of the one who shares.
#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use nex_collab::wire::PersonId;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// The bytes a second that go to the others, and the most at once.
    /// When a program writes more, they get the screen as it is then.
    const RATE: f64 = (256 << 10) as f64;
    const MOST: f64 = (1 << 20) as f64;

    struct Meter {
        left: f64,
        since: Instant,
        /// Something was left out.
        behind: bool,
    }

    impl Meter {
        fn refill(&mut self) {
            let now = Instant::now();
            let more = (now - self.since).as_secs_f64() * RATE;
            (self.left, self.since) = ((self.left + more).min(MOST), now);
        }

        /// Whether so many bytes may go out.
        fn take(&mut self, bytes: usize) -> bool {
            self.refill();
            self.behind |= self.left < bytes as f64;
            if !self.behind {
                self.left -= bytes as f64;
            }
            !self.behind
        }
    }

    /// The terminal that is shared from here.
    #[derive(Default)]
    pub struct Mine {
        shared: Option<Shared>,
        /// The others may type: chosen before it is shared, and while it is.
        pub typing: bool,
        last: u32,
    }

    struct Shared {
        /// The shell in the Terminal panel.
        pane: u64,
        info: TerminalInfo,
        meter: Arc<Mutex<Meter>>,
        /// Who typed last, and when.
        typist: Option<(PersonId, f64)>,
    }

    impl Mine {
        pub fn is_shared(&self) -> bool {
            self.shared.is_some()
        }
    }

    /// Starts a shell for the others, in the shared folder if there is one.
    pub fn share(app: &mut App, ctx: &egui::Context) {
        let Some(session) = app.collab.session.as_ref().filter(|s| s.is_host()) else {
            return;
        };
        if app.collab.mine.is_shared() {
            return;
        }
        let Some(line) = session.terminal_line() else {
            return;
        };
        let dir = session.folder().map(|f| f.root.clone());
        let Some(pane) = crate::terminal::open_shared(app, ctx, dir) else {
            return;
        };
        let mine = &mut app.collab.mine;
        let Some(shell) = app.terminal.running(pane) else {
            return;
        };
        mine.last += 1;
        let id = mine.last;
        let size = shell.session.size();
        let info = TerminalInfo {
            id,
            name: shell.session.title(),
            rows: size.rows,
            cols: size.cols,
            typing: mine.typing,
        };
        let meter = Arc::new(Mutex::new(Meter {
            left: MOST,
            since: Instant::now(),
            behind: false,
        }));
        let count = meter.clone();
        shell.session.set_tap(Some(Box::new(move |bytes| {
            if count.lock().expect("meter").take(bytes.len()) {
                line(id, bytes);
            }
        })));
        mine.shared = Some(Shared {
            pane,
            info: info.clone(),
            meter,
            typist: None,
        });
        if let Some(s) = &mut app.collab.session {
            s.share_terminal(Some(info));
        }
        app.notify(ctx, "The others see this terminal now");
    }

    /// Takes it back. The shell goes on here, for oneself.
    pub fn unshare(app: &mut App) {
        if let Some(s) = &mut app.collab.session {
            s.share_terminal(None);
        }
        app.terminal.shared = None;
        // the next one is only watched, until that is chosen again
        app.collab.mine.typing = false;
        if let Some(shared) = app.collab.mine.shared.take() {
            if let Some(p) = app.terminal.running(shared.pane) {
                p.session.set_tap(None);
            }
        }
    }

    /// Somebody wants to see the terminal.
    pub fn watches(app: &mut App, who: PersonId) {
        send_screen(app, Some(who));
    }

    /// Sends what is on the terminal. The screen is held meanwhile, so that
    /// what is written next goes out after it.
    fn send_screen(app: &mut App, to: Option<PersonId>) {
        let Some(shared) = &app.collab.mine.shared else {
            return;
        };
        let Some(pane) = app.terminal.running(shared.pane) else {
            return;
        };
        let mut screen = pane.session.screen();
        let picture = crate::terminal::snapshot(&mut screen);
        if to.is_none() {
            shared.meter.lock().expect("meter").behind = false;
        }
        if let Some(s) = &app.collab.session {
            s.show_terminal(shared.info.id, to, picture);
        }
        drop(screen);
    }

    /// Somebody types in it.
    pub fn typed(app: &mut App, ctx: &egui::Context, who: PersonId, keys: &[u8]) {
        let Some(shared) = &mut app.collab.mine.shared else {
            return;
        };
        // (it may have been turned off while this was on its way)
        if !shared.info.typing || !app.collab.session.as_ref().is_some_and(|s| s.is_host()) {
            return;
        }
        if let Some(p) = app.terminal.running(shared.pane) {
            p.session.write_for_others(keys);
            shared.typist = Some((who, ctx.input(|i| i.time)));
        }
    }

    /// Once a frame.
    pub fn frame(app: &mut App, ctx: &egui::Context) {
        let host = app.collab.session.as_ref().is_some_and(|s| s.is_host());
        let mine = &mut app.collab.mine;
        let Some(shared) = &mut mine.shared else {
            return;
        };
        let Some(pane) = app.terminal.running(shared.pane).filter(|_| host) else {
            // the shell ended, or was closed
            unshare(app);
            if host {
                app.notify(ctx, "The shared terminal has ended");
            }
            return;
        };
        let size = pane.session.size();
        let grid = (shared.info.rows, shared.info.cols) != (size.rows, size.cols);
        if grid || shared.info.typing != mine.typing {
            shared.info = TerminalInfo {
                rows: size.rows,
                cols: size.cols,
                typing: mine.typing,
                ..shared.info.clone()
            };
            if let Some(s) = &mut app.collab.session {
                s.share_terminal(Some(shared.info.clone()));
            }
        }
        let caught_up = {
            let mut m = shared.meter.lock().expect("meter");
            m.refill();
            if m.behind && m.left < MOST / 2.0 {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
            m.behind && m.left >= MOST / 2.0
        };
        let now = ctx.input(|i| i.time);
        let typist = shared.typist.filter(|(_, at)| now - at < 2.0);
        let label = match typist.and_then(|(who, _)| {
            let people = &app.collab.session.as_ref()?.people;
            people.get(&who).map(|p| p.info.name.clone())
        }) {
            Some(name) => {
                ctx.request_repaint_after(Duration::from_secs(1));
                format!("Stop Sharing ({name} types)")
            }
            None => "Stop Sharing".into(),
        };
        app.terminal.shared = Some((shared.pane, label));
        if grid || caught_up {
            send_screen(app, None);
        }
    }
}
