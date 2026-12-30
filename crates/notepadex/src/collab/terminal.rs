//! The shared terminal. The one who shares starts a shell for it, which
//! runs on their computer and is in their Terminal panel like any other;
//! the others see it in a panel of their own, and type in it while they
//! are let. It is taken back with a click, and with the session.
//!
//! Unless the user says otherwise, that shell is limited
//! ([`crate::restricted::limits_shared`]): it opens the shared folder, and
//! connects to the sites the user allows.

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
    host.map_or_else(
        || crate::native_lang::ui("The other").into_owned(),
        |p| p.info.name.clone(),
    )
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
    let zoom = app.terminal_zoom;
    let theirs = &mut app.collab.theirs;
    dock.show(ui, DOCK_KEY, place, 260.0, t.bg, |ui, dock| {
        let Some(pane) = &mut theirs.pane else {
            return;
        };
        let title = if types {
            format!("{TITLE} - what you type runs on the computer of {who}")
        } else {
            crate::said!("{TITLE} - {who}: {} (only watching)", pane.session.title())
        };
        hide = dock.caption(ui, DOCK_KEY, &title, place, &t).close;
        if std::mem::take(&mut theirs.focus) {
            ui.memory_mut(|m| m.request_focus(shared_focus_id()));
        }
        let body = ui.available_rect_before_wrap();
        // the panel keeps its size
        ui.allocate_rect(body, egui::Sense::hover());
        acts = pane.ui(ui, body, true, shared_focus_id(), &t, &[], zoom).1;
    });
    app.panels.dock = dock;
    for act in acts {
        match act {
            Act::Activate => app.collab.theirs.focus = true,
            Act::OpenUrl(url) => crate::netpath::open_link(&ctx, &url),
            Act::Zoom(steps) => app.zoom_terminals(steps),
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
    use crate::collab::Action;
    use crate::restricted::SharedSites;
    use egui::RichText;
    use nex_collab::wire::PersonId;
    use std::path::{Path, PathBuf};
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
        /// The next one is not limited.
        pub free: bool,
        last: u32,
        /// The sites, as they are being typed.
        typed: String,
        /// Those chosen, when they were read, and for which folder.
        sites: Option<(Instant, Option<PathBuf>, Result<SharedSites, String>)>,
        trouble: Trouble,
    }

    /// Why a terminal cannot be limited here. Finding that out starts a
    /// program, and looks at the shared folder: another thread does it.
    #[derive(Default)]
    struct Trouble {
        look: crate::drives::Look<Option<String>>,
        /// For this folder and these sites,
        of: Option<(Option<PathBuf>, Result<SharedSites, String>)>,
        /// that is why, if at all; None: not known yet.
        why: Option<Option<String>>,
    }

    struct Shared {
        /// The shell in the Terminal panel.
        pane: u64,
        info: TerminalInfo,
        /// What it is limited to, if it is.
        limits: Option<Limited>,
        meter: Arc<Mutex<Meter>>,
        /// Who typed last, and when.
        typist: Option<(PersonId, f64)>,
    }

    /// What a terminal was limited to as it started.
    struct Limited {
        folder: Option<PathBuf>,
        /// It connects anywhere, which cannot be changed any more.
        any_site: bool,
    }

    impl Mine {
        pub fn is_shared(&self) -> bool {
            self.shared.is_some()
        }

        fn limits(&self) -> Option<&Limited> {
            self.shared.as_ref()?.limits.as_ref()
        }
    }

    /// Whether a terminal is shared that is limited.
    pub fn is_limited(app: &App) -> bool {
        app.collab.mine.limits().is_some()
    }

    fn shared_folder(app: &App) -> Option<PathBuf> {
        let folder = app.collab.session.as_ref()?.folder()?;
        Some(folder.root.clone())
    }

    /// The folder that the sites are chosen for.
    fn place(app: &App) -> Option<PathBuf> {
        match &app.collab.mine.shared {
            Some(s) => s.limits.as_ref()?.folder.clone(),
            None => shared_folder(app),
        }
    }

    /// Reads the sites when they may have changed: other windows and the
    /// question about a blocked one change them too.
    pub fn read_sites(app: &mut App) {
        const RECHECK: Duration = Duration::from_secs(1);
        let folder = place(app);
        let known = app.collab.mine.sites.as_ref();
        if known.is_none_or(|(at, of, _)| at.elapsed() > RECHECK || *of != folder) {
            let sites = crate::restricted::shared_sites(folder.as_deref());
            app.collab.mine.sites = Some((Instant::now(), folder, sites));
        }
        let mine = &mut app.collab.mine;
        let Some((_, folder, sites)) = &mine.sites else {
            return;
        };
        let known = &mut mine.trouble;
        let same =
            |(f, s): &(Option<PathBuf>, Result<SharedSites, String>)| f == folder && s == sites;
        if !known.of.as_ref().is_some_and(same) {
            known.of = Some((folder.clone(), sites.clone()));
            known.why = None;
            known.look.forget();
        }
        let of = folder.clone().unwrap_or_else(crate::app::local_config_dir);
        let ask = || {
            let (folder, sites) = (folder.clone(), sites.clone());
            move || Some(trouble(folder.as_deref(), &sites))
        };
        if let Some(why) = known.look.again(&of, 5 * RECHECK, ask) {
            known.why = Some(why);
        }
    }

    /// The user changed the sites.
    pub fn set_sites(app: &mut App, ctx: &egui::Context, sites: SharedSites, text: String) {
        let folder = place(app);
        app.collab.mine.typed = text;
        let known = app.collab.mine.sites.take();
        if known.is_none_or(|(_, _, old)| old.as_ref() != Ok(&sites)) {
            crate::restricted::set_shared_sites(app, ctx, folder.as_deref(), sites);
        }
        ctx.request_repaint();
    }

    /// Why a terminal cannot be limited here, if so.
    fn trouble(folder: Option<&Path>, sites: &Result<SharedSites, String>) -> Option<String> {
        let any = match sites {
            Ok(s) => s.any,
            Err(e) => return Some(e.clone()),
        };
        if folder.is_some_and(nex_fence::holds_home) {
            return Some("The shared folder holds your home folder, so a limit would leave nearly everything open. Share a smaller folder.".into());
        }
        // (what a server can do shows when the terminal starts)
        if folder.is_some_and(|f| nex_core::there::locate(f).is_some()) {
            return None;
        }
        let can = if any {
            nex_fence::guest_support()
        } else {
            nex_fence::guest_sites_support()
        };
        can.err()
    }

    /// What the Collaborate window says about the terminal.
    pub fn section(app: &App, s: &nex_collab::Session, ui: &mut Ui, action: &mut Option<Action>) {
        let mine = &app.collab.mine;
        let shared = mine.is_shared();
        let limited = if shared {
            mine.limits().is_some()
        } else {
            !mine.free
        };
        let folder = place(app);
        let none = Ok(SharedSites::default());
        let sites = mine.sites.as_ref().map_or(&none, |s| &s.2);
        let looking = || Some("Looking at what a terminal can be limited to here...".to_owned());
        let trouble =
            (limited && !shared).then(|| mine.trouble.why.clone().unwrap_or_else(looking));
        let trouble = trouble.flatten();
        let warn = ui.visuals().warn_fg_color;
        ui.separator();
        ui.label(RichText::new("Terminal").strong());
        ui.horizontal(|ui| {
            ui.weak(if shared {
                "The others see the shared terminal."
            } else {
                "Starts a new shell that the others see."
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if shared && ui.button("Stop Sharing Terminal").clicked() {
                    *action = Some(Action::StopTerminal);
                }
                let share = egui::Button::new("Share Terminal");
                if !shared && ui.add_enabled(trouble.is_none(), share).clicked() {
                    *action = Some(Action::ShareTerminal);
                }
            });
        });
        let mut typing = mine.typing && s.others_can_edit();
        let allow = egui::Checkbox::new(&mut typing, "The others can type in it");
        if ui.add_enabled(s.others_can_edit(), allow).changed() {
            *action = Some(Action::LetType(typing));
        }
        let mut limit = limited;
        let tick = egui::Checkbox::new(&mut limit, "Limit it to what I share");
        let tick = ui.add_enabled(!shared, tick);
        let tick = tick.on_disabled_hover_text("To change this, stop sharing the terminal first");
        if tick.changed() {
            *action = Some(Action::Limit(limit));
        }
        if limited {
            let name = folder.as_deref().map(|f| match f.file_name() {
                Some(n) => n.to_string_lossy().into_owned(),
                None => f.display().to_string(),
            });
            let what = match (name, shared) {
                (Some(n), _) => format!("Of your files, it opens only the folder \"{n}\", hidden files included."),
                (None, false) => "No folder is shared, so it starts in an empty one and opens none of your files.".into(),
                (None, true) => "It opens none of your files.".into(),
            };
            ui.add(egui::Label::new(RichText::new(what).weak()).wrap());
            if let Some(why) = &trouble {
                let text = RichText::new(why).color(ui.visuals().error_fg_color);
                ui.add(egui::Label::new(text).wrap());
                #[cfg(windows)]
                if nex_fence::support().is_err()
                    && ui.button("Set Up in Program Access...").clicked()
                {
                    *action = Some(Action::Access);
                }
            }
            if let Ok(sites) = sites {
                choose_sites(mine, sites, ui, action);
            }
        }
        if typing && !limited {
            let risk = "They run commands on this computer as you, and reach all your files, \
                        not only the shared ones.";
            ui.add(egui::Label::new(RichText::new(risk).color(warn)).wrap());
        } else if typing && folder.is_some() {
            let risk = "They can change every file in the folder, also those that you run later.";
            ui.add(egui::Label::new(RichText::new(risk).color(warn)).wrap());
        }
    }

    fn choose_sites(mine: &Mine, sites: &SharedSites, ui: &mut Ui, action: &mut Option<Action>) {
        let title = |any| if any { "Any site" } else { "Only these sites" };
        let mut new = sites.clone();
        let mut typed = mine.typed.clone();
        let fixed = mine.limits().is_some_and(|l| l.any_site);
        ui.horizontal(|ui| {
            ui.label("It may connect to:");
            if fixed {
                ui.label(title(true));
                return;
            }
            let list = egui::ComboBox::from_id_salt("shared terminal sites")
                .selected_text(title(new.any))
                .show_ui(ui, |ui| {
                    for any in [false, true] {
                        ui.selectable_value(&mut new.any, any, title(any));
                    }
                });
            crate::a11y::rename(&list.response, "Sites of the shared terminal");
        });
        if fixed || new.any {
            let text = "Programs on this computer and in your network can be reached too.";
            ui.weak(text);
        } else {
            crate::fence::sites(ui, "the shared terminal", &mut new.list, &mut typed);
            if !nex_fence::guests_kept_from_here() {
                ui.weak("Programs on this computer can be reached too.");
            }
        }
        if new != *sites || typed != mine.typed {
            *action = Some(Action::Sites(new, typed));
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
        let dir = shared_folder(app);
        let limited = !app.collab.mine.free;
        let limits = if limited {
            let sites = crate::restricted::shared_sites(dir.as_deref());
            Some(Limited {
                folder: dir.clone(),
                any_site: sites.is_ok_and(|s| s.any),
            })
        } else {
            None
        };
        app.collab.problem.clear();
        let pane = match crate::terminal::open_shared(app, ctx, dir, limited) {
            Ok(Some(pane)) => pane,
            Ok(None) => return,
            Err(e) => {
                app.collab.problem = format!("The terminal cannot be shared: {e}");
                app.collab.window = true;
                return;
            }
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
            limits,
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
        // the next one is only watched and limited, until that is chosen
        // again
        app.collab.mine.typing = false;
        app.collab.mine.free = false;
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
            None => crate::native_lang::ui("Stop Sharing").into_owned(),
        };
        app.terminal.shared = Some((shared.pane, label));
        if grid || caught_up {
            send_screen(app, None);
        }
    }
}
