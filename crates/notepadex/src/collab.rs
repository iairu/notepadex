//! File > Collaborate: several people edit the same documents at once
//! (crate nex_collab), connected directly or through a relay.
//!
//! * Share This Document… starts a session: this NotepadEX listens, and
//!   the invitation (one line of text to send by chat or mail) tells the
//!   others where. More documents can be added to the session.
//! * Join Session… takes an invitation; the shared documents open in tabs.
//! * Whoever comes with the invitation waits until the one who shares lets
//!   them in ([`knocks`]), and the invitation expires.
//! * Everybody's caret and selections show in the editor in their colour,
//!   with their name; the Collaborate window lists who is where, goes to
//!   them or follows them.
//!
//! The shared text goes into and out of the ordinary document between two
//! frames ([`frame`]), so every editing command works on it, and undo
//! takes back one's own changes only. When the session ends, the others
//! keep the text as an unsaved document of their own.
//!
//! * Share Project Folder… shares a whole folder ([`folder`]): the others
//!   see its files in the Shared Project panel ([`panel`]), where they open
//!   and search them, and what they save is saved in the folder. They can
//!   make, rename and delete files, too.
//! * Share Terminal… ([`terminal`]) shows the others a shell that runs
//!   here, and has them type in it while that is allowed.
//!
//! * Voice Call ([`call`]) talks to those in the session or the channel.
//! * Share Screen… ([`screen`]) shows them a screen, which they look at in
//!   a window.
//! * Channels… ([`channels`]) are places that stay: whoever is in one can
//!   talk, write its notes and show the others what they share.
//!
//! The web app shares and joins through a relay, as a browser page cannot
//! listen for others. It has no terminal of its own, and no channels.

mod call;
#[cfg(not(target_arch = "wasm32"))]
pub mod channels;
mod folder;
mod guard;
mod panel;
mod screen;
mod terminal;

pub use guard::{answered, Waiting};

use crate::app::App;
use crate::editor::Peer;
use crate::motion::UiExt as _;
use egui::{Color32, RichText};
use nex_collab::wire::{Ask, DocId, DocInfo, PersonId};
use nex_collab::{Event, Internet, Invite, Options, Relay, Session, State as Link, Through};
use nex_core::{Document, Eol};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub use panel::{panel_ui, TITLE as PANEL_TITLE};
pub use terminal::ui as terminal_ui;

pub const CMD_SHARE: i32 = 913_700;
pub const CMD_JOIN: i32 = 913_701;
pub const CMD_WINDOW: i32 = 913_702;
pub const CMD_COPY_INVITE: i32 = 913_703;
pub const CMD_STOP_SHARING: i32 = 913_704;
pub const CMD_LEAVE: i32 = 913_705;
pub const CMD_SHARE_FOLDER: i32 = 913_706;
/// The Shared Project panel.
pub const CMD_PANEL: i32 = 913_707;
pub const CMD_CHANNELS: i32 = 913_708;
/// Joins the voice call, or leaves it.
pub const CMD_CALL: i32 = 913_709;
pub const CMD_MUTE: i32 = 913_710;
pub const CMD_SHARE_TERMINAL: i32 = 913_711;
pub const CMD_STOP_TERMINAL: i32 = 913_712;
/// The Shared Terminal panel.
pub const CMD_TERMINAL: i32 = 913_713;
pub const CMD_SHARE_SCREEN: i32 = 913_714;
pub const CMD_STOP_SCREEN: i32 = 913_715;

pub const MENU_TITLE: &str = "Collaborate";
/// What the chosen name and options are kept in.
const CONFIG: &str = "collaboration.json";
/// The relay offered when none was chosen, set when NotepadEX is built.
const RELAY: &str = match option_env!("NOTEPADEX_RELAY") {
    Some(relay) => relay,
    None => "",
};
/// How long a name stands at a caret after it moved, in seconds.
const NAME_SHOWN: f64 = 2.5;
/// How long invitations may last, in minutes (the same as in
/// `settings_json::stores`), and how long they do when nothing was chosen.
const LIFETIMES: [(u64, &str); 4] = [
    (15, "15 minutes"),
    (60, "1 hour"),
    (480, "8 hours"),
    (1440, "1 day"),
];
const LIFETIME: u64 = 60;
/// How long the question whether to let somebody in takes no click after it
/// changed, in seconds: a click meant for what was there before is no
/// answer.
const CALM: f64 = 0.7;

pub fn handles(id: i32) -> bool {
    (CMD_SHARE..=CMD_STOP_SCREEN).contains(&id)
}

/// What the web app does not have: a terminal of its own, and channels,
/// whose members listen for each other.
fn is_desktop(id: i32) -> bool {
    matches!(id, CMD_CHANNELS | CMD_SHARE_TERMINAL | CMD_STOP_TERMINAL)
}

/// The menu's items: title and command (0: a separator).
const MENU: [(&str, i32); 19] = [
    ("Share This Document…", CMD_SHARE),
    ("Share Project Folder…", CMD_SHARE_FOLDER),
    ("Share Terminal…", CMD_SHARE_TERMINAL),
    ("Stop Sharing This Document", CMD_STOP_SHARING),
    ("Stop Sharing Terminal", CMD_STOP_TERMINAL),
    ("Copy Invitation", CMD_COPY_INVITE),
    ("", 0),
    ("Join Session…", CMD_JOIN),
    ("People and Documents…", CMD_WINDOW),
    (PANEL_TITLE, CMD_PANEL),
    (terminal::TITLE, CMD_TERMINAL),
    ("", 0),
    ("Channels…", CMD_CHANNELS),
    ("Join or Leave Voice Call", CMD_CALL),
    ("Mute or Unmute Microphone", CMD_MUTE),
    ("Share Screen…", CMD_SHARE_SCREEN),
    ("Stop Sharing Screen", CMD_STOP_SCREEN),
    ("", 0),
    ("Leave or End Session", CMD_LEAVE),
];

/// The items there are here.
pub fn menu() -> impl Iterator<Item = (&'static str, i32)> {
    let there = |m: &(&str, i32)| !(crate::platform::IS_WEB && is_desktop(m.1));
    MENU.into_iter().filter(there)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    menu()
        .filter(|(_, id)| *id != 0)
        .map(|(t, id)| (format!("{MENU_TITLE}: {t}"), id))
}

pub fn enabled(app: &App, id: i32) -> bool {
    if crate::platform::IS_WEB && is_desktop(id) {
        return false;
    }
    let live = app.collab.session.as_ref();
    let host = live.is_some_and(|s| s.is_host());
    match id {
        CMD_SHARE => live.is_none() || (host && shared_id(app, app.active).is_none()),
        CMD_SHARE_FOLDER => has_folders() && (live.is_none() || (host && !shares_folder(app))),
        CMD_PANEL => {
            live.is_some_and(|s| s.project.is_some())
                || app.panels.is_open(crate::panels::Panel::SharedProject)
        }
        CMD_TERMINAL => live.is_some_and(|s| !s.is_host() && s.terminal().is_some()),
        #[cfg(not(target_arch = "wasm32"))]
        CMD_SHARE_TERMINAL => host && !app.collab.mine.is_shared(),
        #[cfg(not(target_arch = "wasm32"))]
        CMD_STOP_TERMINAL => app.collab.mine.is_shared(),
        CMD_JOIN => live.is_none(),
        CMD_COPY_INVITE => host,
        // (a file of the shared folder is shared with it)
        CMD_STOP_SHARING => {
            host && shared_id(app, app.active)
                .is_some_and(|id| live.is_some_and(|s| !s.is_quiet(id)))
        }
        CMD_LEAVE => live.is_some(),
        CMD_CALL => call::place(app).is_some(),
        CMD_MUTE => app.collab.calls.is_on(),
        CMD_SHARE_SCREEN => !shows_screen(app) && call::here(app).is_some(),
        CMD_STOP_SCREEN => shows_screen(app),
        _ => true,
    }
}

/// Whether a screen is shown to others from here, on which NotepadEX may be
/// seen. True since a few frames before the first picture of it is taken.
pub fn shows_screen(app: &App) -> bool {
    app.collab.screens.is_on()
}

/// Whether a folder is shared from here.
fn shares_folder(app: &App) -> bool {
    let session = app.collab.session.as_ref();
    session.is_some_and(|s| s.folder().is_some())
}

/// Whether folders can be shared from here: not every browser opens them.
fn has_folders() -> bool {
    #[cfg(target_arch = "wasm32")]
    return crate::platform::web_fs::has_folders();
    #[cfg(not(target_arch = "wasm32"))]
    true
}

/// A shared document in a tab here.
struct Open {
    tab: u64,
    /// The tab's clone in another view, which has the document when the
    /// tab is closed.
    twin: Option<u64>,
    guard: guard::Guard,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Page {
    #[cfg_attr(not(target_arch = "wasm32"), default)]
    Share,
    #[cfg_attr(target_arch = "wasm32", default)]
    Join,
}

#[derive(Default)]
pub struct Collab {
    session: Option<Session>,
    open: BTreeMap<DocId, Open>,
    /// Goes along with this person: their document and their caret.
    follow: Option<PersonId>,
    /// What each person's caret was last, and when it moved.
    moved: BTreeMap<PersonId, (Vec<(usize, usize)>, f64)>,
    /// The tabs that may be shared with the passwords and keys in them.
    cleared: std::collections::HashSet<u64>,
    window: bool,
    page: Page,
    /// The fields of the window.
    name: String,
    can_edit: bool,
    internet: bool,
    /// The address of the relay, or nothing.
    relay: String,
    /// How long invitations last, in minutes.
    minutes: u64,
    invitation: String,
    /// What went wrong last, shown in the window.
    problem: String,
    /// When "Copied" stops showing beside the invitation's button.
    copied: f64,
    /// Who asked to be let in when the question was last shown, and since
    /// when it looks like that.
    asking: (Vec<(bool, nex_collab::wire::KnockId)>, f64),
    loaded: bool,
    /// A folder is to be shared, not the document: this one.
    whole: bool,
    dir: Option<PathBuf>,
    host: folder::Host,
    calls: call::Calls,
    screens: screen::Screens,
    #[cfg(not(target_arch = "wasm32"))]
    channels: channels::Channels,
    #[cfg(not(target_arch = "wasm32"))]
    mine: terminal::Mine,
    guest: panel::Guest,
    theirs: terminal::Theirs,
}

impl Collab {
    /// `settings.json` changed them: read again when they are needed.
    pub fn reload_settings(&mut self) {
        self.loaded = false;
    }

    /// The name and options used last time.
    fn load(&mut self) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let stored = crate::settings_json::stores::read(CONFIG)
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .unwrap_or_default();
        self.name = stored["name"].as_str().map_or_else(
            || {
                ["USER", "USERNAME"]
                    .iter()
                    .find_map(|v| std::env::var(v).ok())
                    .unwrap_or_default()
            },
            str::to_string,
        );
        self.can_edit = stored["others_can_edit"].as_bool().unwrap_or(true);
        self.internet = stored["internet"].as_bool().unwrap_or(false);
        self.relay = stored["relay"].as_str().unwrap_or(RELAY).into();
        let minutes = stored["invitation_minutes"].as_u64();
        self.minutes = minutes
            .filter(|m| LIFETIMES.iter().any(|l| l.0 == *m))
            .unwrap_or(LIFETIME);
    }

    /// How long invitations last.
    fn lifetime(&mut self) -> Duration {
        self.load();
        Duration::from_secs(self.minutes * 60)
    }

    /// The name to sign comments with.
    pub fn author(&mut self) -> String {
        self.load();
        self.name.trim().to_string()
    }

    fn store(&self) {
        // only a choice is kept: another version may offer another relay
        let relay = self.relay.trim();
        let relay = (relay != RELAY).then_some(relay);
        let v = serde_json::json!({
            "name": self.name,
            "others_can_edit": self.can_edit,
            "internet": self.internet,
            "relay": relay,
            "invitation_minutes": self.minutes,
        });
        let _ = crate::settings_json::stores::write(
            CONFIG,
            &serde_json::to_string_pretty(&v).unwrap_or_default(),
        );
    }
}

/// The colour of a person, on a light or a dark page (the accents of
/// Catppuccin Latte and Mocha).
fn colour(id: PersonId, dark: bool) -> Color32 {
    if crate::roles::high() {
        let lanes = &crate::roles::roles_on(dark).lanes;
        return lanes[id as usize % lanes.len()];
    }
    const LIGHT: [u32; 8] = [
        0x1e66f5, 0xd20f39, 0x40a02b, 0x8839ef, 0xfe640b, 0x179299, 0xea76cb, 0xdf8e1d,
    ];
    const DARK: [u32; 8] = [
        0x89b4fa, 0xf38ba8, 0xa6e3a1, 0xcba6f7, 0xfab387, 0x94e2d5, 0xf5c2e7, 0xf9e2af,
    ];
    let c = if dark { DARK } else { LIGHT }[id as usize % 8];
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// The shared document that tab `index` shows.
fn shared_id(app: &App, index: usize) -> Option<DocId> {
    let tab = app.tabs.get(index)?;
    let ids = [Some(tab.id), tab.split.twin];
    app.collab
        .open
        .iter()
        .find(|(_, o)| ids.contains(&Some(o.tab)))
        .map(|(id, _)| *id)
}

/// Whether others see or edit the document of tab `index`, or its folder is
/// shared.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_shared(app: &App, index: usize) -> bool {
    let path = app.tabs[index].doc.path.as_deref();
    let session = app.collab.session.as_ref();
    let folder = session.and_then(|s| s.folder()).map(|f| &f.root);
    shared_id(app, index).is_some()
        || is_notes(app, index)
        || path.zip(folder).is_some_and(|(p, dir)| p.starts_with(dir))
}

/// Whether tab `index` shows the notes of the channel, which are kept with
/// the channel.
pub fn is_notes(app: &App, index: usize) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return channels::is_notes(app, index);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (app, index);
        false
    }
}

/// Whether closing tab `index` loses nothing, although it is not saved:
/// the document is somebody else's, and still in the session.
pub fn kept_elsewhere(app: &App, index: usize) -> bool {
    if is_notes(app, index) {
        return true;
    }
    app.tabs[index].doc.path.is_none()
        && shared_id(app, index).is_some()
        && app
            .collab
            .session
            .as_ref()
            .is_some_and(|s| !s.is_host() && s.state == Link::Live)
}

fn wake(ctx: &egui::Context) -> nex_collab::Wake {
    let ctx = ctx.clone();
    Arc::new(move || ctx.request_repaint())
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if !enabled(app, id) {
        let why = match id {
            CMD_COPY_INVITE | CMD_STOP_SHARING => "Nothing is shared from here",
            CMD_SHARE_FOLDER if shares_folder(app) => "A folder is shared already",
            CMD_PANEL => "Nobody shares a folder with you",
            CMD_TERMINAL => "Nobody shares a terminal with you",
            CMD_STOP_TERMINAL => "No terminal is shared from here",
            _ if crate::platform::IS_WEB && is_desktop(id) => "Not in the web app",
            CMD_SHARE_FOLDER if !has_folders() => "This browser cannot open folders",
            CMD_SHARE_TERMINAL if app.collab.session.is_none() => {
                "Share a document or a folder first, then the terminal"
            }
            CMD_SHARE_TERMINAL => "Only the person who shares can, and one terminal at a time",
            CMD_LEAVE => "There is no session",
            CMD_CALL => "Join a session or a channel first, to talk to the others",
            CMD_MUTE => "You are in no voice call",
            CMD_SHARE_SCREEN if shows_screen(app) => "Your screen is shown already",
            CMD_SHARE_SCREEN => "Join a session or a channel first, to show the others a screen",
            CMD_STOP_SCREEN => "Your screen is not shown",
            _ => "You are in a session already",
        };
        return app.notify(ctx, why);
    }
    app.collab.load();
    app.collab.problem.clear();
    match id {
        // one more document for the session that is there
        CMD_SHARE if app.collab.session.is_some() => share_tab(app, ctx, app.active),
        CMD_SHARE | CMD_SHARE_FOLDER => {
            app.collab.whole = id == CMD_SHARE_FOLDER;
            app.collab.page = Page::Share;
            app.collab.window = true;
        }
        CMD_PANEL => app.panels.toggle(crate::panels::Panel::SharedProject),
        CMD_JOIN => {
            app.collab.page = Page::Join;
            app.collab.window = true;
        }
        CMD_TERMINAL => terminal::toggle(app),
        // (the window asks what the others may do in it)
        CMD_WINDOW | CMD_SHARE_TERMINAL => app.collab.window = true,
        #[cfg(not(target_arch = "wasm32"))]
        CMD_STOP_TERMINAL => {
            terminal::unshare(app);
            app.notify(ctx, "The terminal is no longer shared");
        }
        CMD_COPY_INVITE => copy_invitation(app, ctx),
        CMD_STOP_SHARING => {
            if let Some(id) = shared_id(app, app.active) {
                stop_sharing(app, id);
                app.notify(ctx, "This document is no longer shared");
            }
        }
        CMD_LEAVE => leave(app, ctx),
        #[cfg(not(target_arch = "wasm32"))]
        CMD_CHANNELS => channels::window(app),
        CMD_CALL => call::toggle(app, ctx),
        CMD_MUTE => call::mute(app),
        CMD_SHARE_SCREEN => screen::share_here(app, ctx),
        CMD_STOP_SCREEN => screen::stop(app),
        _ => {}
    }
}

fn copy_invitation(app: &mut App, ctx: &egui::Context) {
    let session = app.collab.session.as_ref();
    if let Some(s) = session {
        // it lasts its whole time from now on
        s.extend_invitation();
    }
    let Some(i) = session.and_then(|s| s.invite()) else {
        return;
    };
    ctx.copy_text(i.to_string());
    app.collab.copied = ctx.input(|i| i.time) + 3.0;
    app.notify(
        ctx,
        "Invitation copied: send it to the people you want to work with",
    );
}

fn eol_name(e: Eol) -> &'static str {
    match e {
        Eol::Windows => "crlf",
        Eol::Unix => "lf",
        Eol::Mac => "cr",
    }
}

/// The folder offered to be shared: the one chosen, else the first of the
/// workspace.
fn offered(app: &App) -> Option<PathBuf> {
    let chosen = app.collab.dir.clone();
    chosen.or_else(|| app.panels.folders.first().cloned())
}

/// Chooses the folder to share: one of the workspace, or another.
fn folder_menu(app: &App, ui: &mut egui::Ui, action: &mut Option<Action>) {
    let name = |d: &std::path::Path| match d.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => d.display().to_string(),
    };
    let now = offered(app);
    let title = now
        .as_deref()
        .map_or(crate::native_lang::ui("Choose a folder").into_owned(), name);
    let list = egui::ComboBox::from_id_salt("collab_folder").selected_text(title);
    let r = list.show_ui(ui, |ui| {
        for d in &app.panels.folders {
            let r = ui.button(name(d)).on_hover_text(d.display().to_string());
            if r.clicked() {
                *action = Some(Action::Choose(d.clone()));
                ui.close();
            }
        }
        if ui.button("Other Folder…").clicked() {
            *action = Some(Action::Browse);
            ui.close();
        }
    });
    if let Some(d) = now {
        r.response.on_hover_text(d.display().to_string());
    }
}

/// Starts a session with the current document or a folder.
fn start(app: &mut App, ctx: &egui::Context) {
    let whole = app.collab.whole.then(|| offered(app));
    if whole == Some(None) {
        app.collab.problem = "Choose the folder to share.".into();
        return;
    }
    if whole.is_none() {
        let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
        if unshareable(app, index).is_empty() && guard::ask(app, index, Waiting::Start) {
            return;
        }
    }
    let c = &mut app.collab;
    let relay = c.relay.trim();
    // the web app has no other way
    let relay = if crate::platform::IS_WEB || c.internet && !relay.is_empty() {
        let Some(r) = Relay::parse(relay) else {
            c.problem = "This is not the address of a relay: it looks like \
                         wss://relay.example.com"
                .into();
            return;
        };
        Some(r)
    } else {
        None
    };
    c.store();
    let options = Options {
        name: c.name.clone(),
        can_edit: c.can_edit,
        internet: c.internet,
        relay,
        lifetime: c.lifetime(),
    };
    match Session::host(&options, wake(ctx)) {
        Ok(s) => {
            c.session = Some(s);
            c.problem.clear();
            let dir = whole.flatten();
            if let Some(dir) = &dir {
                folder::share(app, ctx, dir);
            }
            if dir.is_none() {
                share_tab(app, ctx, app.active);
            }
            let shared = shares_folder(app) || !app.collab.open.is_empty();
            if !shared {
                app.collab.session = None;
            }
        }
        Err(e) => c.problem = format!("Sharing could not start: {e}"),
    }
}

/// Why tab `index`, which holds its document, cannot be shared; nothing
/// when it can.
fn unshareable(app: &App, index: usize) -> &'static str {
    let tab = &app.tabs[index];
    let special = crate::image_view::shows(app, index)
        || crate::pdf_view::shows(app, index)
        || crate::hex_view::shows(app, index);
    if tab.doc.is_encrypted() {
        "A password-protected document is not shared: the others would get its plain text."
    } else if special {
        "Only text can be shared."
    } else if tab.doc.is_outside() || tab.doc.len_bytes() > nex_collab::MAX_TEXT {
        "This document is too large to share (more than 32 MB)."
    } else {
        ""
    }
}

/// The user said whether others may have a file of the folder.
fn folder_allowed(app: &mut App, ctx: &egui::Context, path: std::path::PathBuf, yes: bool) {
    folder::allowed(app, ctx, path, yes);
}

/// Adds tab `index` to the session.
fn share_tab(app: &mut App, ctx: &egui::Context, index: usize) {
    let index = crate::views::document_index(app, index.min(app.tabs.len() - 1));
    let why = unshareable(app, index);
    if !why.is_empty() {
        app.collab.problem = why.into();
        app.collab.window = true;
        return app.notify(ctx, why);
    }
    if guard::ask(app, index, Waiting::Share) {
        return;
    }
    let name = app.tabs[index].name();
    if share_doc(app, index, None).is_some() {
        app.notify(ctx, crate::said!("\"{name}\" is shared"));
    }
}

/// The same without checks. With its path in the shared folder it opens
/// only for those who ask for it.
fn share_doc(app: &mut App, index: usize, path: Option<String>) -> Option<DocId> {
    let tab = &app.tabs[index];
    let info = DocInfo {
        name: tab.name(),
        eol: eol_name(tab.doc.eol).into(),
        language: app.lsp.chosen.get(&tab.id).map(|l| l.name.to_string()),
    };
    let (id, twin) = (tab.id, tab.split.twin);
    let session = app.collab.session.as_mut()?;
    let doc = session.share_at(info, &tab.doc, path)?;
    let open = Open {
        tab: id,
        twin,
        guard: Default::default(),
    };
    app.collab.open.insert(doc, open);
    Some(doc)
}

fn stop_sharing(app: &mut App, id: DocId) {
    if let Some(s) = &mut app.collab.session {
        s.unshare(id);
    }
    close_doc(app, id);
}

fn join(app: &mut App, ctx: &egui::Context) {
    let c = &mut app.collab;
    match Invite::parse(&c.invitation) {
        Some(i) => {
            c.store();
            c.problem.clear();
            c.invitation.clear();
            c.session = Some(Session::join(i, &c.name, wake(ctx)));
        }
        None => {
            c.problem = "This is not a whole invitation: it is one long line that starts with \
                         notepadex-share:"
                .into();
        }
    }
}

fn leave(app: &mut App, ctx: &egui::Context) {
    let host = app.collab.session.as_ref().is_some_and(|s| s.is_host());
    // the last words typed go out first
    sync(app, ctx);
    if let Some(s) = &mut app.collab.session {
        s.leave();
    }
    over(app);
    app.notify(
        ctx,
        if host {
            "The session is over"
        } else {
            "You left the session; its documents stay here as your copies"
        },
    );
}

/// NotepadEX closes: says goodbye, so that the others know at once.
#[cfg(not(target_arch = "wasm32"))]
pub fn exit(app: &mut App) {
    call::end(app);
    screen::stop(app);
    let was_in = channels::leave(app);
    let session = app.collab.session.take();
    if session.is_some() || was_in {
        if let Some(mut s) = session {
            s.leave();
        }
        // the goodbye is sent by threads of their own
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
}

/// The session is over: the tabs are ordinary documents again.
fn over(app: &mut App) {
    folder::close_behind(app);
    app.collab.host = Default::default();
    #[cfg(not(target_arch = "wasm32"))]
    terminal::unshare(app);
    app.collab.guest = Default::default();
    app.collab.theirs = Default::default();
    app.panels.close(crate::panels::Panel::SharedProject);
    app.collab.session = None;
    app.collab.cleared.clear();
    crate::leaks::session_over(app);
    app.collab.follow = None;
    app.collab.moved.clear();
    let ids: Vec<DocId> = app.collab.open.keys().copied().collect();
    for id in ids {
        close_doc(app, id);
    }
}

/// Document `id` is no longer shared: its tab goes on without the others.
fn close_doc(app: &mut App, id: DocId) {
    let Some(open) = app.collab.open.remove(&id) else {
        return;
    };
    for t in &mut app.tabs {
        if t.id == open.tab || Some(t.id) == open.twin {
            t.view.peers.clear();
            if std::mem::take(&mut t.view.watching) {
                t.view.read_only = false;
            }
        }
    }
}

/// Opens a document of somebody else's session in a tab.
fn open_doc(app: &mut App, id: DocId) {
    let Some(session) = &mut app.collab.session else {
        return;
    };
    let watching = !session.can_edit;
    let Some(shared) = session.docs.get_mut(&id) else {
        return;
    };
    let text = shared.text();
    let mut doc = if shared.info.eol == "cr" {
        // held with LFs, as in the document it comes from
        Document::from_text(&text.replace('\n', "\r"))
    } else {
        Document::from_text(&text)
    };
    doc.encoding = nex_core::Encoding::Utf8;
    doc.eol = match shared.info.eol.as_str() {
        "crlf" => Eol::Windows,
        "cr" => Eol::Mac,
        _ => Eol::Unix,
    };
    let info = shared.info.clone();
    // it is in no file here
    doc.mark_dirty();
    app.push_opened(doc);
    let index = app.active;
    let tab = &mut app.tabs[index];
    tab.untitled = info.name.clone();
    tab.view.read_only = watching;
    tab.view.watching = watching;
    let tab_id = tab.id;
    let language = info
        .language
        .as_deref()
        .and_then(nex_core::lang::by_name)
        .unwrap_or_else(|| nex_core::lang::detect(std::path::Path::new(&info.name)));
    app.lsp.chosen.insert(tab_id, language);
    let open = Open {
        tab: tab_id,
        twin: None,
        guard: Default::default(),
    };
    app.collab.open.insert(id, open);
}

/// Once a frame, after the commands ran: what was typed here goes out,
/// what others typed comes in.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.collab.session.is_some() {
        poll(app, ctx);
    }
    if app.collab.session.is_some() {
        sync(app, ctx);
    }
    panel::send_saves(app, ctx);
    folder::frame(app, ctx);
    if app.collab.session.is_some() {
        cursors(app, ctx);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        terminal::frame(app, ctx);
        channels::frame(app, ctx);
    }
    call::frame(app, ctx);
    screen::frame(app, ctx);
    guard::window(app, ctx);
    show(app, ctx);
    knocks(app, ctx);
}

/// Another folder is shared by somebody else, or none any more.
fn project_changed(app: &mut App, ctx: &egui::Context) {
    use crate::panels::Panel;
    let project = app.collab.session.as_ref().and_then(|s| s.project.clone());
    match project {
        Some(p) => {
            // its files may only have changed
            if !std::mem::replace(&mut app.collab.guest.told, true) {
                app.panels.show(Panel::SharedProject);
                app.notify(ctx, format!("The folder \"{}\" is shared with you", p.name));
            }
        }
        None if app.collab.guest.told => {
            app.collab.guest = Default::default();
            app.panels.close(Panel::SharedProject);
            app.notify(ctx, "The folder is no longer shared");
        }
        None => {}
    }
}

/// File > Save of tab `index`, a file of somebody else's folder: it is
/// saved there. False when it is an ordinary document here, or only to be
/// watched.
pub fn save(app: &mut App, index: usize) -> bool {
    let holder = crate::views::document_index(app, index);
    if app.tabs[holder].doc.path.is_some() {
        return false;
    }
    let Some(id) = shared_id(app, index) else {
        return false;
    };
    let there = app.collab.session.as_ref().is_some_and(|s| {
        !s.is_host()
            && s.can_edit
            && s.state == Link::Live
            && s.project.is_some()
            && s.path(id).is_some()
    });
    if there && !app.collab.guest.to_save.contains(&id) {
        app.collab.guest.to_save.push(id);
    }
    there
}

/// Tab `index` was written to its file.
pub fn saved(app: &mut App, index: usize) {
    folder::saved(app, index);
}

fn poll(app: &mut App, ctx: &egui::Context) {
    let Some(session) = &mut app.collab.session else {
        return;
    };
    for e in session.poll() {
        match e {
            Event::Opened(id) => open_doc(app, id),
            Event::Closed(id) => {
                let name = app
                    .collab
                    .open
                    .get(&id)
                    .and_then(|o| app.tabs.iter().find(|t| t.id == o.tab))
                    .map(|t| t.name());
                close_doc(app, id);
                if let Some(name) = name {
                    app.notify(
                        ctx,
                        format!("\"{name}\" is no longer shared; it stays here as your copy"),
                    );
                }
            }
            Event::Joined(name) => app.notify(ctx, crate::said!("{name} joined")),
            Event::Left(name) => app.notify(ctx, crate::said!("{name} left")),
            Event::Knocked(name) => {
                app.notify(ctx, format!("{name} wants to join your session"));
                if !ctx.input(|i| i.focused) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                        egui::UserAttentionType::Informational,
                    ));
                }
            }
            Event::Waiting => app.notify(ctx, "Waiting for the person who shares to let you in"),
            Event::Connected => {
                screen::again(app, call::Place::Session);
                app.notify(ctx, "Connected to the session");
            }
            Event::Lost => {
                app.collab.guest.lost();
                app.collab.theirs.lost();
                app.notify(
                    ctx,
                    "Connection lost: go on editing, the changes are exchanged when it is back",
                );
            }
            Event::Called(who, on) => call::called(app, ctx, call::Place::Session, who, on),
            Event::Screened(who, on) => screen::event(app, ctx, call::Place::Session, who, on),
            Event::Tiles(who, n, tiles) => {
                screen::tiles(app, call::Place::Session, who, n, tiles);
            }
            // of channels
            Event::Posted(_)
            | Event::Marked(..)
            | Event::Brought(_)
            | Event::Reach(_)
            | Event::Rekeyed(_)
            | Event::Know(_)
            | Event::Applied(_) => {}
            Event::Project => project_changed(app, ctx),
            Event::Answered(n, answer) => panel::answered(app, ctx, n, answer),
            Event::Asked(who, n, ask) => folder::asked(app, ctx, who, n, ask),
            Event::Renamed(id) => renamed(app, id),
            Event::Terminal => terminal::changed(app, ctx),
            Event::Output(bytes) => terminal::output(app, &bytes),
            #[cfg(not(target_arch = "wasm32"))]
            Event::Watches(who) => terminal::watches(app, who),
            #[cfg(not(target_arch = "wasm32"))]
            Event::Typed(who, keys) => terminal::typed(app, ctx, who, &keys),
            #[cfg(target_arch = "wasm32")]
            Event::Watches(_) | Event::Typed(..) => {}
            Event::Ended(why) => {
                over(app);
                app.notify(ctx, why.clone());
                app.collab.problem = why;
                return;
            }
        }
        ctx.request_repaint();
    }
}

/// A file of somebody else's folder has another name: so has its tab.
fn renamed(app: &mut App, id: DocId) {
    let Some(info) = app
        .collab
        .session
        .as_ref()
        .and_then(|s| s.docs.get(&id))
        .map(|d| d.info.clone())
    else {
        return;
    };
    let tab = app.collab.open.get(&id).map(|o| o.tab);
    let Some(tab) = app.tabs.iter_mut().find(|t| Some(t.id) == tab) else {
        return;
    };
    // one that was saved here has a name of its own
    if tab.doc.path.is_none() {
        let language = nex_core::lang::detect(std::path::Path::new(&info.name));
        tab.untitled = info.name;
        if info.language.is_none() {
            app.lsp.chosen.insert(tab.id, language);
        }
    }
}

/// Brings the tabs and the shared documents together.
fn sync(app: &mut App, ctx: &egui::Context) {
    let ids: Vec<DocId> = app.collab.open.keys().copied().collect();
    for id in ids {
        let Some(o) = app.collab.open.get_mut(&id) else {
            continue;
        };
        let mut at = app.tabs.iter().position(|t| t.id == o.tab);
        if at.is_none() {
            // closed: its clone has the document now
            at = app.tabs.iter().position(|t| Some(t.id) == o.twin);
            if let Some(i) = at {
                o.tab = app.tabs[i].id;
            }
        }
        let Some(tab) = at else {
            app.collab.open.remove(&id);
            // the tab was closed: the one who shares stops sharing it,
            // the others can open it again from the window
            if let Some(s) = &mut app.collab.session {
                if s.is_host() {
                    s.unshare(id);
                } else if s.is_quiet(id) {
                    s.ask(Ask::Close(id));
                }
                // going along with somebody must not open it again
                let who = app.collab.follow.and_then(|p| s.people.get(&p));
                if who.is_some_and(|p| p.doc == Some(id)) {
                    app.collab.follow = None;
                }
            }
            continue;
        };
        o.twin = app.tabs[tab].split.twin;
        let twin = o.twin;
        let index = crate::views::document_index(app, tab);
        // a document that got a password in the meantime is not for others
        if app.tabs[index].doc.is_encrypted()
            && app.collab.session.as_ref().is_some_and(|s| s.is_host())
        {
            stop_sharing(app, id);
            app.notify(
                ctx,
                "The document has a password now, so it is no longer shared",
            );
            continue;
        }
        // a password or key just written waits for the user
        if guard::holds(app, id, index) {
            continue;
        }
        // what stays in its place when others write above it
        let views: Vec<usize> = std::iter::once(tab)
            .chain(app.tabs.iter().position(|t| Some(t.id) == twin))
            .collect();
        let tops: Vec<_> = views
            .iter()
            .map(|&v| {
                let line = app.tabs[v].view.visible_lines.0;
                let doc = &app.tabs[index].doc;
                let begin = app.tabs[v]
                    .view
                    .begin_select
                    .map(|(pos, column)| (doc.text_mark(pos), column));
                (line, doc.line_mark(line.min(doc.len_lines() - 1)), begin)
            })
            .collect();
        let Some(session) = &mut app.collab.session else {
            return;
        };
        match session.sync(id, &mut app.tabs[index].doc) {
            Ok(false) => {}
            Ok(true) => {
                guard::received(app, id, index);
                for (&v, (line, mark, begin)) in views.iter().zip(&tops) {
                    let doc = &app.tabs[index].doc;
                    let now = doc.line_of_mark(mark);
                    let begin = begin
                        .as_ref()
                        .map(|(a, column)| (doc.pos_of_mark(a), *column));
                    let view = &mut app.tabs[v].view;
                    view.begin_select = begin;
                    // the block of a column selection may have come apart;
                    // its selections stay
                    view.rect = None;
                    view.virtual_space = None;
                    if *line > 0 && now != *line {
                        view.shift_lines += now as isize - *line as isize;
                    }
                }
                ctx.request_repaint();
            }
            Err(_) => {
                let mut events = Vec::new();
                session.damaged(&mut events);
                over(app);
                let why = "The session ended because of an edit that did not fit the document";
                app.collab.problem = why.into();
                app.notify(ctx, why);
                return;
            }
        }
    }
    // the documents that are not open here
    if let Some(s) = &mut app.collab.session {
        let open = &app.collab.open;
        for (_, d) in s.docs.iter_mut().filter(|(id, _)| !open.contains_key(id)) {
            // what does not fit shows when the document is opened
            let _ = d.sync_closed();
        }
    }
}

/// Tells the others where the caret is, and shows theirs.
fn cursors(app: &mut App, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let dark = app.settings.colors.bg.intensity() < 0.5;
    let active = app.active.min(app.tabs.len() - 1);
    let mine = own_cursor(app, active);
    // where each shared document is open: its tab, and the one that holds it
    let places: BTreeMap<DocId, (usize, usize)> = app
        .collab
        .open
        .iter()
        .filter_map(|(id, o)| {
            let tab = app.tabs.iter().position(|t| t.id == o.tab)?;
            Some((*id, (tab, crate::views::document_index(app, tab))))
        })
        .collect();
    let c = &mut app.collab;
    let Some(session) = &mut c.session else {
        return;
    };
    if session.set_cursor(mine) {
        // moving the caret oneself ends following
        c.follow = None;
    }

    let mut follow = None;
    let mut shown: BTreeMap<DocId, Vec<Peer>> = BTreeMap::new();
    for (id, p) in &session.people {
        let Some(doc) = p.doc else {
            continue;
        };
        let Some(&(tab, holder)) = places.get(&doc) else {
            continue;
        };
        // (the text here is not the one they are in)
        if c.open.get(&doc).is_some_and(|o| o.guard.is_holding()) {
            continue;
        }
        let text = &app.tabs[holder].doc;
        let sels: Vec<(usize, usize)> = session
            .selections(p, doc)
            .into_iter()
            .map(|(a, b)| (text.offset_to_char(a), text.offset_to_char(b)))
            .collect();
        let moved = c.moved.entry(*id).or_default();
        if moved.0 != sels {
            *moved = (sels.clone(), now);
        }
        let left = moved.1 + NAME_SHOWN - now;
        if left > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left + 0.02));
        }
        if c.follow == Some(*id) {
            follow = sels.first().map(|s| (tab, text.line_of(s.1)));
        }
        shown.entry(doc).or_default().push(Peer {
            name: p.info.name.clone(),
            colour: colour(*id, dark),
            sels,
            named: left > 0.0,
        });
    }
    c.moved.retain(|id, _| session.people.contains_key(id));
    if c.follow.is_some_and(|id| !session.people.contains_key(&id)) {
        c.follow = None;
    }
    for (id, open) in &c.open {
        let peers = shown.remove(id).unwrap_or_default();
        for t in &mut app.tabs {
            if (t.id == open.tab || Some(t.id) == open.twin) && t.view.peers != peers {
                t.view.peers = peers.clone();
                ctx.request_repaint();
            }
        }
    }
    // into the next file, too
    let into = c.follow.and_then(|id| session.people.get(&id)?.doc);
    let into = into.filter(|d| session.docs.contains_key(d) && !c.open.contains_key(d));
    if let Some((tab, line)) = follow {
        show_line(app, tab, line);
    } else if let Some(doc) = into {
        open_theirs(app, doc);
        ctx.request_repaint();
    }
}

/// Opens a document because somebody is in it.
fn open_theirs(app: &mut App, id: DocId) {
    open_doc(app, id);
    stay(app);
    // the one who shares keeps a file of the folder open for those who
    // have it open
    if let Some(s) = app.collab.session.as_mut().filter(|s| s.is_quiet(id)) {
        if let Some(path) = s.path(id).map(str::to_string) {
            s.ask(Ask::Open(path));
        }
    }
}

/// The selections in tab `index`, if its document is shared: byte offsets,
/// the main one first.
fn own_cursor(app: &App, index: usize) -> Option<(DocId, Vec<(usize, usize)>)> {
    let id = shared_id(app, index)?;
    if app
        .collab
        .open
        .get(&id)
        .is_some_and(|o| o.guard.is_holding())
    {
        return None;
    }
    let doc = &app.tabs[crate::views::document_index(app, index)].doc;
    let at = |p| doc.char_to_offset(p);
    let mut sels: Vec<_> = doc
        .selections()
        .iter()
        .take(256)
        .map(|s| (at(s.anchor), at(s.caret)))
        .collect();
    // the main one is the last added
    sels.rotate_right(1);
    Some((id, sels))
}

/// Another tab came to the front, but the user did not move the caret: no
/// reason to stop following somebody.
fn stay(app: &mut App) {
    let at = own_cursor(app, app.active);
    if let Some(s) = &mut app.collab.session {
        s.set_cursor(at);
    }
}

/// Brings `line` of tab `index` on screen, without moving the caret.
fn show_line(app: &mut App, index: usize, line: usize) {
    if app.active != index {
        let id = app.tabs[index].id;
        app.activate(index);
        // the caret did not move: where it is in this document is no
        // reason to stop following
        let c = &mut app.collab;
        let follow = c.follow;
        if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
            app.tabs[i].view.reveal_caret = false;
            stay(app);
        }
        app.collab.follow = follow;
    }
    let Some(tab) = app.tabs.get_mut(index) else {
        return;
    };
    let (first, last) = tab.view.visible_lines;
    // the last line may show only in part
    if line < first || line + 1 >= last.max(first + 2) {
        let height = last.saturating_sub(first).max(2);
        tab.view.scroll_to_line = Some(line.saturating_sub(height / 2));
    }
}

/// Goes to where a person is.
fn go_to(app: &mut App, id: PersonId) {
    let Some(session) = &app.collab.session else {
        return;
    };
    let Some(p) = session.people.get(&id) else {
        return;
    };
    let Some(doc) = p.doc else {
        return;
    };
    if !app.collab.open.contains_key(&doc) {
        open_theirs(app, doc);
    }
    let Some(tab) = app
        .collab
        .open
        .get(&doc)
        .and_then(|o| app.tabs.iter().position(|t| t.id == o.tab))
    else {
        return;
    };
    let session = app.collab.session.as_ref().expect("checked above");
    let Some(&(_, caret)) = session
        .people
        .get(&id)
        .and_then(|p| session.selections(p, doc).first().copied())
        .as_ref()
    else {
        return;
    };
    let d = &app.tabs[crate::views::document_index(app, tab)].doc;
    let line = d.line_of(d.offset_to_char(caret));
    show_line(app, tab, line);
}

/// The people in the session and the channel and the call, for the status
/// bar, the same for a narrow window, and what a click on it opens; None
/// without any.
pub fn status_text(app: &App) -> Option<(String, String, i32)> {
    let session = session_status(app);
    #[cfg(not(target_arch = "wasm32"))]
    let channel = channels::status_text(app);
    #[cfg(target_arch = "wasm32")]
    let channel = None::<(String, String)>;
    let (call, screen) = (call::status_text(app), screen::status_text(app));
    let command = match &channel {
        Some(_) => CMD_CHANNELS,
        None => CMD_WINDOW,
    };
    let parts: Vec<(String, String)> = [session, channel, call, screen]
        .into_iter()
        .flatten()
        .collect();
    if parts.is_empty() {
        return None;
    }
    let (long, short): (Vec<String>, Vec<String>) = parts.into_iter().unzip();
    Some((long.join(" · "), short.join(" "), command))
}

fn session_status(app: &App) -> Option<(String, String)> {
    let s = app.collab.session.as_ref()?;
    let short = format!("+{}", s.people.len());
    let text = match &s.state {
        Link::Connecting if s.is_waiting() => "Waiting to be let in…".into(),
        Link::Connecting => crate::native_lang::ui("Joining…").into_owned(),
        Link::Reconnecting => crate::native_lang::ui("Reconnecting…").into_owned(),
        _ if !s.knocks().is_empty() => match s.knocks() {
            [(_, name)] => format!("{name} wants to join"),
            all => format!("{} people want to join", all.len()),
        },
        _ => match s.people.len() {
            0 => "Sharing: nobody else yet".into(),
            1..=3 => {
                let names: Vec<&str> = s.people.values().map(|p| p.info.name.as_str()).collect();
                crate::said!("With {}", names.join(", "))
            }
            n => crate::said!("With {n} people"),
        },
    };
    #[cfg(not(target_arch = "wasm32"))]
    if app.collab.mine.is_shared() {
        return Some((
            crate::said!("{text}, terminal shared"),
            format!("{short} >_"),
        ));
    }
    Some((text, short))
}

// ----- the window ----------------------------------------------------------

enum Action {
    Start,
    Join,
    Cancel,
    Copy,
    /// Makes a new invitation, and copies it.
    Renew,
    Leave,
    Share,
    /// The folder to share.
    Choose(PathBuf),
    Browse,
    ShareFolder,
    StopFolder,
    #[cfg(not(target_arch = "wasm32"))]
    ShareTerminal,
    #[cfg(not(target_arch = "wasm32"))]
    StopTerminal,
    /// Whether the others may type in the terminal.
    #[cfg(not(target_arch = "wasm32"))]
    LetType(bool),
    /// Whether the next terminal is limited to what is shared.
    #[cfg(not(target_arch = "wasm32"))]
    Limit(bool),
    /// The sites the others reach from it, and the text they were typed as.
    #[cfg(not(target_arch = "wasm32"))]
    Sites(crate::restricted::SharedSites, String),
    /// Shows Program Access, where Windows is set up for limits.
    #[cfg(windows)]
    Access,
    /// Shows the Shared Terminal panel.
    Terminal,
    Stop(DocId),
    Open(DocId),
    GoTo(PersonId),
    Follow(Option<PersonId>),
    Remove(PersonId),
    /// Shows the Shared Project panel.
    Panel,
    Call(call::Action),
    Screen(screen::Action),
}

fn show(app: &mut App, ctx: &egui::Context) {
    if !app.collab.window {
        return;
    }
    app.collab.load();
    let mut open = true;
    let mut action = None;
    let waits = app.collab.session.as_ref().is_some_and(|s| s.is_waiting());
    #[cfg(not(target_arch = "wasm32"))]
    if app.collab.session.as_ref().is_some_and(|s| s.is_host()) {
        terminal::read_sites(app);
    }
    if crate::os_window::escaped(ctx, egui::Id::unique("nex_collaborate")) {
        open = false;
    }
    egui::Window::new(MENU_TITLE)
        .id(egui::Id::unique("nex_collaborate"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .default_pos(ctx.content_rect().center() - egui::vec2(230.0, 200.0))
        .show(ctx, |ui| {
            ui.set_width(crate::narrow::width(ui.ctx(), 460.0));
            match app.collab.session.as_ref().map(|s| s.state.clone()) {
                None => outside(app, ui, &mut action),
                Some(Link::Connecting) => {
                    ui.horizontal(|ui| {
                        ui.busy();
                        ui.label(if waits {
                            "Waiting for the person who shares to let you in…"
                        } else {
                            "Joining the session…"
                        });
                    });
                    ui.add_space(8.0);
                    if ui.button("Cancel").clicked() {
                        action = Some(Action::Cancel);
                    }
                }
                Some(_) => inside(app, ui, &mut action),
            }
            if !app.collab.problem.is_empty() {
                ui.add_space(6.0);
                ui.colored_label(ui.visuals().error_fg_color, &app.collab.problem);
            }
        });
    app.collab.window = open;
    match action {
        Some(Action::Start) => start(app, ctx),
        Some(Action::Join) => join(app, ctx),
        Some(Action::Cancel) => over(app),
        Some(Action::Copy) => copy_invitation(app, ctx),
        Some(Action::Renew) => {
            if let Some(s) = &app.collab.session {
                s.new_invitation();
            }
            copy_invitation(app, ctx);
        }
        Some(Action::Leave) => leave(app, ctx),
        Some(Action::Share) => {
            app.collab.problem.clear();
            share_tab(app, ctx, app.active);
        }
        Some(Action::Choose(dir)) => app.collab.dir = Some(dir),
        #[cfg(target_arch = "wasm32")]
        Some(Action::Browse) => {
            crate::platform::pick_folder_then(app, ctx, |app, ctx, dir| {
                app.collab.dir = Some(dir);
                ctx.request_repaint();
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        Some(Action::Browse) => {
            let mut dialog = rfd::FileDialog::new().set_title("Folder to Share");
            if let Some(d) = offered(app) {
                dialog = dialog.set_directory(d);
            }
            if let Some(d) = dialog.pick_folder() {
                app.collab.dir = Some(d);
            }
        }
        Some(Action::ShareFolder) => {
            app.collab.problem.clear();
            if let Some(d) = offered(app) {
                folder::share(app, ctx, &d);
            }
        }
        Some(Action::StopFolder) => {
            folder::unshare(app);
            // (it would still show the folder)
            #[cfg(not(target_arch = "wasm32"))]
            if terminal::is_limited(app) {
                terminal::unshare(app);
                app.notify(ctx, "The folder and the terminal are no longer shared");
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        Some(Action::ShareTerminal) => terminal::share(app, ctx),
        #[cfg(not(target_arch = "wasm32"))]
        Some(Action::StopTerminal) => terminal::unshare(app),
        #[cfg(not(target_arch = "wasm32"))]
        Some(Action::LetType(yes)) => app.collab.mine.typing = yes,
        #[cfg(not(target_arch = "wasm32"))]
        Some(Action::Limit(yes)) => app.collab.mine.free = !yes,
        #[cfg(not(target_arch = "wasm32"))]
        Some(Action::Sites(sites, text)) => terminal::set_sites(app, ctx, sites, text),
        #[cfg(windows)]
        Some(Action::Access) => crate::fence::run(app, ctx),
        Some(Action::Terminal) => {
            app.collab.theirs.open = false;
            terminal::toggle(app);
        }
        Some(Action::Stop(id)) => stop_sharing(app, id),
        Some(Action::Open(id)) => {
            let tab = app.collab.open.get(&id).map(|o| o.tab);
            match app.tabs.iter().position(|t| Some(t.id) == tab) {
                Some(i) => app.activate(i),
                None => open_theirs(app, id),
            }
        }
        Some(Action::Panel) => app.panels.show(crate::panels::Panel::SharedProject),
        Some(Action::Call(a)) => call::act(app, ctx, call::Place::Session, a),
        Some(Action::Screen(a)) => screen::act(app, ctx, call::Place::Session, a),
        Some(Action::GoTo(id)) => go_to(app, id),
        Some(Action::Follow(id)) => {
            app.collab.follow = id;
            if let Some(id) = id {
                go_to(app, id);
            }
        }
        Some(Action::Remove(id)) => {
            if let Some(s) = &mut app.collab.session {
                s.remove(id);
            }
        }
        None => return,
    }
    ctx.request_repaint();
}

/// The window without a session: share, or join.
fn outside(app: &mut App, ui: &mut egui::Ui, action: &mut Option<Action>) {
    let doc = app.tabs[app.active.min(app.tabs.len() - 1)].name();
    ui.horizontal(|ui| {
        let c = &mut app.collab;
        ui.selectable_value(&mut c.page, Page::Share, "Share");
        ui.selectable_value(&mut c.page, Page::Join, "Join");
    });
    ui.separator();
    let mut folder = String::new();
    app.collab.whole &= has_folders();
    if app.collab.page == Page::Share && has_folders() {
        ui.radio_value(
            &mut app.collab.whole,
            false,
            crate::said!("This document: \"{doc}\""),
        );
        ui.horizontal(|ui| {
            ui.radio_value(&mut app.collab.whole, true, "A project folder:");
            folder_menu(app, ui, action);
        });
        if let Some(d) = offered(app) {
            let name = d.file_name().map(|n| n.to_string_lossy().into_owned());
            folder = name.unwrap_or_else(|| d.display().to_string());
        }
        if app.collab.whole {
            let what = "The others can browse, open and search its files. When they can edit, \
                        they save them here, and make, rename and delete files. Hidden files, \
                        files named in .gitignore and key files are left out.";
            let web = " Keep this page in sight: browsers stop pages that are not.";
            let web = if crate::platform::IS_WEB { web } else { "" };
            ui.add(egui::Label::new(RichText::new(format!("{what}{web}")).weak()).wrap());
        }
        ui.add_space(6.0);
    }
    let c = &mut app.collab;
    ui.horizontal(|ui| {
        let l = ui.label("Your name:");
        ui.add(
            egui::TextEdit::singleline(&mut c.name)
                .hint_text("as the others see it")
                .char_limit(40)
                .desired_width(crate::narrow::field(ui.ctx(), 220.0)),
        )
        .labelled_by(l.id);
    });
    ui.add_space(6.0);
    match c.page {
        Page::Share => {
            ui.checkbox(&mut c.can_edit, "The others can edit, not only watch");
            let web = crate::platform::IS_WEB;
            if !web {
                ui.checkbox(
                    &mut c.internet,
                    "Let people on the internet join (asks your router to open a port)",
                );
            }
            if c.internet || web {
                ui.horizontal(|ui| {
                    ui.add_space(ui.spacing().icon_width + ui.spacing().icon_spacing);
                    let l = ui.label("Relay:");
                    ui.add(
                        egui::TextEdit::singleline(&mut c.relay)
                            .hint_text(if web {
                                "wss://…"
                            } else {
                                "wss://… (optional)"
                            })
                            .char_limit(200)
                            .desired_width(crate::narrow::field(ui.ctx(), 300.0)),
                    )
                    .labelled_by(l.id);
                });
                ui.horizontal(|ui| {
                    ui.add_space(ui.spacing().icon_width + ui.spacing().icon_spacing);
                    ui.add(
                        egui::Label::new(
                            RichText::new(if web {
                                "The web app needs a relay to share. It passes on what it \
                                 cannot read. Keep this page open: the session ends with it."
                            } else {
                                "For people who cannot connect directly, and for the web app. \
                                 It passes on what it cannot read."
                            })
                            .weak(),
                        )
                        .wrap(),
                    );
                });
            }
            ui.horizontal(|ui| {
                let l = ui.label("Invitations expire after:");
                let now = LIFETIMES.iter().find(|l| l.0 == c.minutes);
                egui::ComboBox::from_id_salt("collab_lifetime")
                    .selected_text(now.map_or("", |l| l.1))
                    .show_ui(ui, |ui| {
                        for (minutes, name) in LIFETIMES {
                            ui.selectable_value(&mut c.minutes, minutes, name);
                        }
                    })
                    .response
                    .labelled_by(l.id);
            });
            ui.add_space(6.0);
            ui.weak(if web || c.internet && !c.relay.trim().is_empty() {
                "You get an invitation to send to the others, and are asked \
                     before anybody who has it gets in. The connection is encrypted between them and \
                     this computer, also when it goes through the relay."
            } else {
                "You get an invitation to send to the others, and are asked \
                     before anybody who has it gets in. The connection is encrypted and goes straight \
                     to this computer; there is no server in between."
            });
            ui.add_space(8.0);
            let doc = if c.whole { folder } else { doc };
            let ready = !doc.is_empty() && !(web && c.relay.trim().is_empty());
            let doc = if !doc.is_empty() { doc } else { "…".into() };
            let share = egui::Button::new(crate::said!("Share \"{doc}\""));
            if ui.add_enabled(ready, share).clicked() {
                *action = Some(Action::Start);
            }
        }
        Page::Join => {
            let l = ui.label("Paste the invitation you got:");
            let r = ui
                .add(
                    egui::TextEdit::multiline(&mut c.invitation)
                        .hint_text("notepadex-share:…")
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(l.id);
            if r.changed() {
                c.problem.clear();
            }
            if crate::platform::IS_WEB {
                ui.weak(
                    "The web app connects through a relay: the person who shares has to use \
                     one.",
                );
            }
            ui.add_space(8.0);
            let ready = !c.invitation.trim().is_empty();
            if ui.add_enabled(ready, egui::Button::new("Join")).clicked() {
                *action = Some(Action::Join);
            }
        }
    }
}

/// So many minutes, in words.
fn span(minutes: u64) -> String {
    match minutes {
        1 => crate::native_lang::ui("1 minute").into_owned(),
        // (rounded up, as the minutes are)
        n if n > 90 => crate::said!("{} hours", n.div_ceil(60)),
        n => crate::said!("{n} minutes"),
    }
}

/// Somebody who waits to be let in.
struct Asks {
    /// Into the channel, not into the session.
    channel: bool,
    id: nex_collab::wire::KnockId,
    name: String,
    /// What they see as well.
    code: Option<String>,
}

/// Asks whether to let in those who wait for it, into the session shared
/// here or the channel. It takes no key, as they may be typing.
fn knocks(app: &mut App, ctx: &egui::Context) {
    let mut all: Vec<Asks> = Vec::new();
    if let Some(s) = &app.collab.session {
        all.extend(s.knocks().iter().map(|(id, name)| Asks {
            channel: false,
            id: *id,
            name: name.clone(),
            code: None,
        }));
    }
    let session = !all.is_empty();
    #[cfg(not(target_arch = "wasm32"))]
    let place = {
        let (waiting, place) = channels::applicants(app);
        all.extend(waiting.iter().map(|a| Asks {
            channel: true,
            id: a.id,
            name: a.name.clone(),
            code: Some(a.code.clone()),
        }));
        place.to_string()
    };
    #[cfg(target_arch = "wasm32")]
    let place = String::new();
    let now = ctx.input(|i| i.time);
    let ids: Vec<_> = all.iter().map(|a| (a.channel, a.id)).collect();
    if ids != app.collab.asking.0 {
        app.collab.asking = (ids, now);
    }
    if all.is_empty() {
        return;
    }
    let calm = app.collab.asking.1 + CALM - now;
    if calm > 0.0 {
        ctx.request_repaint_after(Duration::from_secs_f64(calm + 0.02));
    }
    let others_edit = app
        .collab
        .session
        .as_ref()
        .is_some_and(|s| s.others_can_edit());
    #[cfg(not(target_arch = "wasm32"))]
    let types = app.collab.mine.is_shared() && app.collab.mine.typing && others_edit;
    #[cfg(target_arch = "wasm32")]
    let types = false;
    #[cfg(not(target_arch = "wasm32"))]
    let limited = terminal::is_limited(app);
    #[cfg(target_arch = "wasm32")]
    let limited = false;
    let gets = match (others_edit, types) {
        (_, true) if limited => {
            "They will see and edit what you share, and can run commands in the terminal you \
             share, which is limited."
        }
        (_, true) => {
            "They will see and edit what you share, and can run any command on this computer in \
             the terminal you share."
        }
        (true, _) => "They will see what you share, and can edit it.",
        _ => "They will see what you share, and cannot edit it.",
    };
    let mut answer = None;
    egui::Window::new("Let Them In?")
        .id(egui::Id::unique("nex_collab_knocks"))
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 80.0))
        .show(ctx, |ui| {
            ui.set_width(crate::narrow::width(ui.ctx(), 380.0));
            for a in &all {
                ui.push_id((a.channel, a.id), |ui| {
                    let to = match a.channel {
                        true => crate::said!(" the channel \"{place}\""),
                        false => String::new(),
                    };
                    let asks = format!("\"{}\" wants to join{to}", a.name);
                    ui.add(egui::Label::new(RichText::new(asks).strong()).wrap());
                    if let Some(code) = &a.code {
                        ui.label(crate::said!("Their code: {code}"));
                    }
                    ui.add_enabled_ui(calm <= 0.0, |ui| {
                        ui.horizontal(|ui| {
                            if ui.button("Let In").clicked() {
                                answer = Some((a.channel, a.id, true));
                            }
                            if ui.button("Decline").clicked() {
                                answer = Some((a.channel, a.id, false));
                            }
                        });
                    });
                    ui.add_space(6.0);
                });
            }
            if session {
                let gets = RichText::new(gets);
                let gets = match types {
                    true => gets.color(ui.visuals().warn_fg_color),
                    false => gets,
                };
                ui.add(egui::Label::new(gets).wrap());
            }
            let channel = all.iter().any(|a| a.channel);
            if channel {
                let gets = "Whoever you let into the channel is a member from then on: they read \
                            and write its notes, and come back without a question.";
                ui.add(egui::Label::new(gets).wrap());
            }
            let doubt = match channel {
                true => {
                    "The name is what they typed. To be sure, ask them for the code that their \
                     NotepadEX shows. If you do not expect them, decline."
                }
                false => "The name is what they typed. If you do not expect them, decline.",
            };
            ui.add(egui::Label::new(RichText::new(doubt).weak()).wrap());
        });
    match answer {
        #[cfg(not(target_arch = "wasm32"))]
        Some((true, id, yes)) => channels::admit(app, id, yes),
        Some((_, id, yes)) => {
            if let Some(s) = &mut app.collab.session {
                s.admit(id, yes);
            }
        }
        None => return,
    }
    ctx.request_repaint();
}

/// The window in a session: the invitation, the people, the documents.
fn inside(app: &App, ui: &mut egui::Ui, action: &mut Option<Action>) {
    let c = &app.collab;
    let Some(s) = &c.session else {
        return;
    };
    let dark = app.settings.colors.bg.intensity() < 0.5;
    if s.is_host() {
        ui.horizontal(|ui| {
            if ui.button("Copy Invitation").clicked() {
                *action = Some(Action::Copy);
            }
            if c.copied > ui.input(|i| i.time) {
                ui.label("✔ Copied");
            } else {
                ui.weak("Send it to the people you want to work with.");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let hint = "Copies a new one. Those sent before let nobody in any more; who \
                            is here stays.";
                if ui.button("New Invitation").on_hover_text(hint).clicked() {
                    *action = Some(Action::Renew);
                }
            });
        });
        if let Some(left) = s.invitation_left() {
            ui.weak(match left.as_secs().div_ceil(60) {
                0 => "The invitation has expired. Copy Invitation makes a new one.".into(),
                n => format!(
                    "The invitation expires in {}. Copying it again starts that time anew.",
                    span(n)
                ),
            });
            // the minutes go on
            ui.ctx().request_repaint_after(Duration::from_secs(20));
        }
        ui.add_space(4.0);
        let relay = s.relay().map(|r| r.name()).unwrap_or_default();
        let internet = match s.internet() {
            // the relay is the only way
            _ if crate::platform::IS_WEB => String::new(),
            Internet::Off => {
                "People on your network or VPN can join. For the internet, end the session \
                 and share again with that option."
                    .to_string()
            }
            Internet::Asking => "Asking your router to let people on the internet in…".into(),
            Internet::Open(a) => {
                format!("People on the internet can join too, through {a}.")
            }
            // the relay does it
            Internet::Closed(_) if s.through() == Through::Open => String::new(),
            Internet::Closed(why) if s.through() != Through::Off => {
                format!("People on the internet cannot connect directly: {why}.")
            }
            Internet::Closed(why) => format!(
                "Only people on your network or VPN can join: {why}. A relay, or a VPN such \
                 as Tailscale, reaches people elsewhere."
            ),
        };
        let through = match s.through() {
            Through::Off => String::new(),
            Through::Asking => format!("Connecting to the relay {relay}…"),
            Through::Open => format!(
                "People anywhere can join, also with the web app: who cannot connect \
                 directly goes through the relay {relay}."
            ),
            Through::Closed(why) => {
                format!("The relay {relay} cannot be used: {why}. Trying again…")
            }
        };
        for line in [internet, through] {
            if !line.is_empty() {
                ui.weak(line);
            }
        }
        ui.separator();
    } else if s.state == Link::Reconnecting {
        ui.horizontal(|ui| {
            ui.busy();
            ui.label("Connection lost, trying again. You can go on editing.");
        });
        ui.separator();
    } else if !s.can_edit {
        ui.weak("You are watching: only the person who shares can edit.");
        ui.separator();
    }
    if let Some(relay) = s.relay().filter(|_| !s.is_host() && s.state == Link::Live) {
        ui.weak(format!(
            "Connected through the relay {}, which cannot read what is sent.",
            relay.name()
        ));
        ui.separator();
    }

    let name_of = |id: DocId| {
        let open = c
            .open
            .get(&id)
            .and_then(|o| app.tabs.iter().find(|t| t.id == o.tab));
        match (open, s.docs.get(&id)) {
            (Some(t), _) => t.name(),
            (None, Some(d)) => d.info.name.clone(),
            _ => String::new(),
        }
    };
    ui.label(RichText::new("People").strong());
    let dot = |ui: &mut egui::Ui, id: PersonId| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 16.0), egui::Sense::hover());
        ui.painter()
            .circle_filled(r.center(), 5.0, colour(id, dark));
    };
    ui.horizontal(|ui| {
        dot(ui, s.me);
        ui.label(format!("{} (you)", s.name));
    });
    for (id, p) in &s.people {
        ui.push_id(id, |ui| {
            ui.horizontal(|ui| {
                dot(ui, *id);
                ui.label(&p.info.name);
                ui.weak(match p.doc {
                    _ if p.info.away => "connection lost".to_string(),
                    Some(d) => format!("in {}", name_of(d)),
                    None => "elsewhere".into(),
                });
                call::badge(app, ui, call::Place::Session, *id, p.call);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if s.is_host() && ui.button("Remove").clicked() {
                        *action = Some(Action::Remove(*id));
                    }
                    let mut follows = c.follow == Some(*id);
                    ui.add_enabled_ui(p.doc.is_some(), |ui| {
                        if ui.toggle_value(&mut follows, "Follow").clicked() {
                            *action = Some(Action::Follow(follows.then_some(*id)));
                        }
                        if ui.button("Go To").clicked() {
                            *action = Some(Action::GoTo(*id));
                        }
                    });
                });
            });
            screen::offer(app, ui, call::Place::Session, *id, p.screen, &mut |a| {
                *action = Some(Action::Screen(a))
            });
        });
    }
    if s.people.is_empty() {
        ui.weak("Nobody else is here yet.");
    }
    ui.add_space(4.0);
    call::bar(app, ui, call::Place::Session, &mut |a| {
        *action = Some(Action::Call(a))
    });
    screen::bar(app, ui, call::Place::Session, &mut |a| {
        *action = Some(Action::Screen(a))
    });
    if s.is_host() && has_folders() {
        ui.separator();
        ui.label(RichText::new("Project folder").strong());
        ui.horizontal(|ui| match s.folder() {
            Some(f) => {
                ui.label(&f.name)
                    .on_hover_text(f.root.display().to_string());
                ui.weak(match f.len() {
                    None => "is being read…".into(),
                    Some(1) => "1 file".into(),
                    Some(n) => crate::said!("{n} files"),
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Stop Sharing Folder").clicked() {
                        *action = Some(Action::StopFolder);
                    }
                });
            }
            None => {
                folder_menu(app, ui, action);
                let share = egui::Button::new("Share Folder");
                if ui.add_enabled(offered(app).is_some(), share).clicked() {
                    *action = Some(Action::ShareFolder);
                }
            }
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    if s.is_host() {
        terminal::section(app, s, ui, action);
    }
    if let Some(t) = s.terminal().filter(|_| !s.is_host()) {
        ui.separator();
        ui.label(RichText::new("Terminal").strong());
        ui.horizontal(|ui| {
            if ui.link(&t.name).clicked() {
                *action = Some(Action::Terminal);
            }
            ui.weak(if s.can_type() {
                "you can type in it"
            } else {
                "you can only watch it"
            });
        });
    }
    if let Some(p) = &s.project {
        ui.separator();
        ui.label(RichText::new("Project folder").strong());
        ui.horizontal(|ui| {
            if ui.link(&p.name).clicked() {
                *action = Some(Action::Panel);
            }
            ui.weak("in the Shared Project panel");
        });
    }
    ui.separator();
    ui.label(RichText::new("Shared documents").strong());
    for id in s.docs.keys() {
        ui.push_id(("doc", id), |ui| {
            ui.horizontal(|ui| {
                let link = ui.link(name_of(*id));
                let link = match s.path(*id) {
                    Some(path) => link.on_hover_text(path),
                    None => link,
                };
                if link.clicked() {
                    *action = Some(Action::Open(*id));
                }
                if !c.open.contains_key(id) {
                    ui.weak("closed here");
                }
                if s.is_quiet(*id) {
                    ui.weak("in the folder");
                } else if s.is_host() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Stop Sharing").clicked() {
                            *action = Some(Action::Stop(*id));
                        }
                    });
                }
            });
        });
    }
    if s.docs.is_empty() {
        ui.weak("None.");
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if s.is_host() && shared_id(app, app.active).is_none() {
            let doc = app.tabs[app.active.min(app.tabs.len() - 1)].name();
            if ui.button(crate::said!("Share \"{doc}\" Too")).clicked() {
                *action = Some(Action::Share);
            }
        }
        let end = if s.is_host() {
            "End Session"
        } else {
            "Leave Session"
        };
        if ui.button(end).clicked() {
            *action = Some(Action::Leave);
        }
    });
}

/// Development hooks: NOTEPADEX_COLLAB_SHARE=file shares the current
/// document at once and writes the invitation there;
/// NOTEPADEX_COLLAB_JOIN=file joins with it. With
/// NOTEPADEX_COLLAB_FOLDER=dir, that folder is shared instead.
/// NOTEPADEX_COLLAB_WINDOW opens the window.
#[cfg(not(target_arch = "wasm32"))]
pub fn dev_start(app: &mut App, ctx: &egui::Context) {
    if std::env::var_os("NOTEPADEX_COLLAB_WINDOW").is_some() {
        app.collab.window = true;
    }
    if let Ok(path) = std::env::var("NOTEPADEX_COLLAB_SHARE") {
        app.collab.load();
        app.collab.dir = std::env::var_os("NOTEPADEX_COLLAB_FOLDER").map(PathBuf::from);
        app.collab.whole = app.collab.dir.is_some();
        start(app, ctx);
        if let Some(i) = app.collab.session.as_ref().and_then(|s| s.invite()) {
            let _ = std::fs::write(path, i.to_string());
        }
    } else if let Ok(path) = std::env::var("NOTEPADEX_COLLAB_JOIN") {
        app.collab.load();
        app.collab.invitation = std::fs::read_to_string(path).unwrap_or_default();
        join(app, ctx);
    }
}

/// For the interface tests: shares `dir`, and returns the invitation for
/// this computer.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub fn test_share(app: &mut App, ctx: &egui::Context, dir: &std::path::Path) -> String {
    app.collab.load();
    app.collab.name = "Ann".into();
    app.collab.dir = Some(dir.to_path_buf());
    app.collab.whole = true;
    start(app, ctx);
    let s = app.collab.session.as_ref().expect(&app.collab.problem);
    let i = s.invite().unwrap();
    let port = s.port().unwrap();
    Invite {
        addresses: vec![("127.0.0.1".parse().unwrap(), port)],
        ..i
    }
    .to_string()
}

/// For the interface tests: opens the Channels window.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub fn test_channels(app: &mut App) {
    app.collab.load();
    app.collab.name = "Ann".into();
    channels::window(app);
}

/// For the interface tests: the channel one is in.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub fn test_live(app: &mut App) -> Option<&mut nex_collab::channel::Live> {
    app.collab.channels.live_mut()
}

/// For the interface tests: whether one can type in the other's terminal.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub fn test_types(app: &mut App) -> bool {
    let types = app.collab.session.as_ref().is_some_and(|s| s.can_type());
    types && app.collab.theirs.open
}

/// For the interface tests: whether the screen of somebody is seen here.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub fn test_sees(app: &mut App) -> bool {
    app.collab.screens.has_picture()
}

/// For the interface tests: joins with an invitation.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub fn test_join(app: &mut App, ctx: &egui::Context, invitation: &str) {
    app.collab.load();
    app.collab.name = "Bob".into();
    app.collab.invitation = invitation.into();
    join(app, ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_in_the_menu_and_the_palette() {
        for id in CMD_SHARE..=CMD_STOP_SCREEN {
            assert!(handles(id) && MENU.iter().any(|m| m.1 == id));
            assert!(palette_entries().any(|e| e.1 == id));
        }
    }

    #[test]
    fn the_web_app_has_all_but_terminals_and_channels() {
        let missing: Vec<&str> = MENU
            .iter()
            .filter(|m| is_desktop(m.1))
            .map(|m| m.0)
            .collect();
        assert_eq!(
            missing,
            ["Share Terminal…", "Stop Sharing Terminal", "Channels…"]
        );
    }

    #[test]
    fn neighbours_have_different_colours() {
        for dark in [false, true] {
            for id in 8..15 {
                assert_ne!(colour(id, dark), colour(id + 1, dark));
            }
        }
    }
}
