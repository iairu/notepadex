//! File > Collaborate > Channels: places where the same people meet again
//! (nex_collab::channel). One is in one channel at a time, besides any
//! session.

use super::call::{self, Place};
use super::{cursors, guard, open_doc, screen, share_tab, sync, unshareable, wake, Open, Waiting};
use crate::app::App;
use crate::motion::UiExt as _;
use egui::RichText;
use nex_collab::channel::{line_edits, Channel, Live, News};
use nex_collab::members::Key;
use nex_collab::wire::{Applicant, DocId, KnockId, PersonId, Posting};
use nex_collab::{Options, Relay, Session, Through};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const CONFIG: &str = "channels.json";
/// How often the invitation shown to the channel is looked at: the
/// addresses of this computer change.
const POST_EVERY: Duration = Duration::from_secs(5);

/// A channel in the list.
#[derive(Clone, Serialize, Deserialize)]
struct Kept {
    channel: Channel,
    /// Goes into it when NotepadEX starts.
    #[serde(default)]
    at_start: bool,
}

#[derive(Default)]
pub struct Channels {
    list: Vec<Kept>,
    loaded: bool,
    live: Option<Live>,
    /// The notes in a tab, as `Collab::open`.
    open: BTreeMap<DocId, Open>,
    follow: Option<PersonId>,
    moved: BTreeMap<PersonId, (Vec<(usize, usize)>, f64)>,
    window: bool,
    /// The session here is shown to the channel.
    showing: bool,
    posted: Option<Instant>,
    /// The fields of the window.
    new_name: String,
    new_relay: String,
    invitation: String,
    problem: String,
    copied: Option<([u8; 16], f64)>,
    /// The fields are done with: they fold away once.
    fold: bool,
    /// The channel that is about to be deleted from the list.
    deleting: Option<[u8; 16]>,
    /// The one of an earlier version that is about to get member keys.
    closing: Option<[u8; 16]>,
}

impl Channels {
    /// The notes, while they are open.
    pub(super) fn open(&self) -> impl Iterator<Item = &Open> {
        self.open.values()
    }

    pub(super) fn open_mut(&mut self) -> impl Iterator<Item = &mut Open> {
        self.open.values_mut()
    }

    pub fn live(&self) -> Option<&Live> {
        self.live.as_ref()
    }

    pub fn live_mut(&mut self) -> Option<&mut Live> {
        self.live.as_mut()
    }

    fn is_live(&self, id: &[u8; 16]) -> bool {
        self.live.as_ref().is_some_and(|l| l.channel.id == *id)
    }
}

fn parse(text: &str) -> Vec<Kept> {
    serde_json::from_str(text).unwrap_or_default()
}

/// The list as it is stored. An error when it is encrypted and cannot be
/// opened: it must not be written over then.
fn read() -> Result<Vec<Kept>, String> {
    #[allow(unused_mut)]
    let mut list = crate::app::read_config(CONFIG).map_or_else(Vec::new, |t| parse(&t));
    #[cfg(not(target_arch = "wasm32"))]
    for k in sealed::read()? {
        // the readable file is the newer one where both are there: it was
        // written without a key, or by an earlier version
        if !list.iter().any(|l| l.channel.id == k.channel.id) {
            list.push(k);
        }
    }
    Ok(list)
}

fn write(list: &[Kept]) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(list).unwrap_or_default();
    #[cfg(not(target_arch = "wasm32"))]
    if sealed::write(&text)? {
        return Ok(());
    }
    crate::app::write_config(CONFIG, &text)?;
    #[cfg(not(target_arch = "wasm32"))]
    sealed::remove();
    Ok(())
}

/// The list encrypted for this computer (crate::vault): whoever has the keys
/// in it can come in as this member.
#[cfg(not(target_arch = "wasm32"))]
mod sealed {
    use super::{parse, Kept, CONFIG};
    use crate::app::{config_dir, local_config_dir};
    use crate::vault::{self, Opened};
    use std::path::PathBuf;

    fn path() -> PathBuf {
        local_config_dir().join("channels.sealed")
    }

    pub fn read() -> Result<Vec<Kept>, String> {
        let bytes = match std::fs::read(path()) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("The channels could not be read: {e}")),
        };
        match vault::open(bytes) {
            Opened::Content(text) => Ok(parse(&String::from_utf8_lossy(&text))),
            Opened::Locked => Err(format!(
                "Your channels are encrypted, and their key could not be read from {}. They are \
                 kept: start NotepadEX again when it can be read.",
                vault::store_name()
            )),
            Opened::Damaged => Err(format!(
                "Your channels could not be read: {} is damaged.",
                path().display()
            )),
        }
    }

    /// Stores the list encrypted in the place of the readable file; false
    /// when that cannot be done. The settings folder of a cloud service is
    /// shared by computers that do not have this one's keys. An error when the list must not be stored readable instead.
    pub fn write(text: &str) -> std::io::Result<bool> {
        if config_dir() != local_config_dir() {
            return Ok(false);
        }
        let Some(sealed) = vault::seal_or_refuse(text.as_bytes())? else {
            return Ok(false);
        };
        let stored = std::fs::create_dir_all(local_config_dir())
            .and_then(|()| nex_core::safe_write::write(path(), sealed));
        if let Err(e) = stored {
            // where a master password is set, nothing goes on readable
            return match vault::master() {
                vault::Master::NotSet => Ok(false),
                _ => Err(e),
            };
        }
        let plain = config_dir().join(crate::profiles::resolve(CONFIG));
        Ok(match std::fs::remove_file(&plain) {
            Ok(()) => true,
            // left there, it would count
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        })
    }

    /// The list of a forgotten master password makes room for a new one.
    pub fn set_aside() {
        if let Ok(Opened::Damaged) = std::fs::read(path()).map(vault::open) {
            let _ = std::fs::rename(path(), path().with_extension("sealed.forgotten"));
        }
    }

    pub fn remove() {
        let _ = std::fs::remove_file(path());
    }

    /// Encrypts a list that is still in the readable file.
    pub fn upgrade(list: &[Kept]) {
        if list.is_empty() || crate::app::read_config(CONFIG).is_none() {
            return;
        }
        if let Ok(text) = serde_json::to_string_pretty(list) {
            let _ = write(&text);
        }
    }
}

/// Encrypts the list, now that there is a master password.
#[cfg(not(target_arch = "wasm32"))]
pub fn seal_stored() {
    if let Ok(list) = read() {
        sealed::upgrade(&list);
    }
}

/// The master password was forgotten, and with it the list.
#[cfg(not(target_arch = "wasm32"))]
pub fn set_aside_forgotten() {
    sealed::set_aside();
}

/// Changes the list and keeps it. Another window may have changed it, too:
/// what is there now is what is changed.
fn change(app: &mut App, change: impl FnOnce(&mut Vec<Kept>)) {
    #[cfg(not(target_arch = "wasm32"))]
    if crate::vault::is_away() {
        // the list cannot be read now: see `lock_changed`
        return;
    }
    let mut list = match read() {
        Ok(list) => list,
        Err(e) => {
            app.collab.channels.problem = e;
            return;
        }
    };
    change(&mut list);
    if let Err(e) = write(&list) {
        app.collab.channels.problem = format!("The channels could not be saved: {e}");
    }
    app.collab.channels.list = list;
}

/// Keeps what the channel is like now.
fn keep(app: &mut App, channel: Channel) {
    change(app, |list| {
        if let Some(k) = list.iter_mut().find(|k| k.channel.id == channel.id) {
            k.channel = channel;
        }
    });
}

/// While NotepadEX is locked, only the channel that one is in has its keys in
/// memory. What it became is kept when NotepadEX is unlocked.
#[cfg(not(target_arch = "wasm32"))]
pub fn lock_changed(app: &mut App, locked: bool) {
    if locked {
        app.collab.channels.list = Vec::new();
    } else if app.collab.channels.loaded {
        match read() {
            Ok(list) => app.collab.channels.list = list,
            Err(e) => app.collab.channels.problem = e,
        }
        keep_live(app);
    }
}

/// The same for the one that one is in.
fn keep_live(app: &mut App) {
    if let Some(c) = app.collab.channels.live().map(|l| l.channel.clone()) {
        keep(app, c);
    }
}

pub fn window(app: &mut App) {
    app.collab.channels.window = true;
}

pub fn is_notes(app: &App, index: usize) -> bool {
    let Some(tab) = app.tabs.get(index) else {
        return false;
    };
    let ids = [Some(tab.id), tab.split.twin];
    tab.doc.path.is_none()
        && app
            .collab
            .channels
            .open
            .values()
            .any(|o| ids.contains(&Some(o.tab)))
}

/// Does `f` with the channel in the place of the session: its notes are a
/// shared document like others.
fn swapped(app: &mut App, f: impl FnOnce(&mut App)) {
    fn swap(app: &mut App) {
        let c = &mut app.collab;
        let ch = &mut c.channels;
        if let Some(l) = &mut ch.live {
            std::mem::swap(&mut c.session, l.session_mut());
            std::mem::swap(&mut c.open, &mut ch.open);
            std::mem::swap(&mut c.follow, &mut ch.follow);
            std::mem::swap(&mut c.moved, &mut ch.moved);
        }
    }
    if app.collab.channels.live.is_some() {
        swap(app);
        f(app);
        swap(app);
    }
}

fn enter(app: &mut App, ctx: &egui::Context, id: [u8; 16]) {
    leave(app);
    app.collab.load();
    app.collab.store();
    let list = read();
    let c = &mut app.collab;
    c.channels.problem.clear();
    let kept = match list {
        Ok(list) => list.into_iter().find(|k| k.channel.id == id),
        Err(e) => {
            c.channels.problem = e;
            None
        }
    };
    if let Some(k) = kept {
        c.channels.live = Some(Live::enter(k.channel, &c.name, wake(ctx)));
    }
}

/// Who waits to be let into the channel, and its name.
pub(super) fn applicants(app: &App) -> (&[Applicant], &str) {
    match app.collab.channels.live() {
        Some(l) => (l.applicants(), &l.channel.name),
        None => (&[], ""),
    }
}

pub(super) fn admit(app: &mut App, id: KnockId, yes: bool) {
    if let Some(l) = app.collab.channels.live_mut() {
        l.admit(id, yes);
    }
}

/// Leaves the channel one is in; false when there is none.
pub fn leave(app: &mut App) -> bool {
    if app.collab.channels.live.is_none() {
        return false;
    }
    if app.collab.calls.is_on() && call::place(app) == Some(Place::Channel) {
        call::end(app);
    }
    let notes = notes_tab(app).map(|i| app.tabs[crate::views::document_index(app, i)].id);
    let doc = notes.and_then(|id| app.tabs.iter_mut().find(|t| t.id == id));
    let held = app.collab.channels.open().any(|o| o.guard.is_holding());
    let ch = &mut app.collab.channels;
    let Some(mut live) = ch.live.take() else {
        return false;
    };
    // the last words typed go out first
    if let Some(tab) = doc {
        match live.notes() {
            Some(id) if !held => {
                if let Some(s) = live.session_mut() {
                    let _ = s.sync(id, &mut tab.doc);
                }
                live.settle(Some(&mut tab.doc));
            }
            // (or was not to go out yet: it stays with the channel here)
            _ => live.meanwhile(&tab.doc),
        }
    }
    let channel = live.leave();
    keep(app, channel);
    close_notes(app);
    let ch = &mut app.collab.channels;
    ch.showing = false;
    ch.follow = None;
    ch.moved.clear();
    true
}

/// The tab with the notes.
fn notes_tab(app: &App) -> Option<usize> {
    let open = app.collab.channels.open.values().next()?;
    let at = |id| app.tabs.iter().position(|t| Some(t.id) == id);
    at(Some(open.tab)).or_else(|| at(open.twin))
}

/// Closes the notes: they are kept with the channel.
fn close_notes(app: &mut App) {
    let all: Vec<Open> = std::mem::take(&mut app.collab.channels.open)
        .into_values()
        .collect();
    for o in all {
        for id in [Some(o.tab), o.twin].into_iter().flatten() {
            app.remove_tab(id);
        }
    }
}

fn show_notes(app: &mut App) {
    match notes_tab(app) {
        Some(i) => app.activate(i),
        None => {
            if let Some(id) = app.collab.channels.live().and_then(|l| l.notes()) {
                swapped(app, |app| open_doc(app, id));
            }
        }
    }
}

/// The notes are another shared document now: the tab goes on with it.
fn attach_notes(app: &mut App) {
    let Some(id) = app.collab.channels.live().and_then(|l| l.notes()) else {
        return;
    };
    let Some(tab) = notes_tab(app) else {
        app.collab.channels.open.clear();
        return;
    };
    let open = std::mem::take(&mut app.collab.channels.open);
    app.collab.channels.open = open.into_values().take(1).map(|o| (id, o)).collect();
    let index = crate::views::document_index(app, tab);
    let session = app.collab.channels.live.as_mut().map(|l| l.session_mut());
    let Some(Some(session)) = session else {
        return;
    };
    let doc = &mut app.tabs[index].doc;
    if let Some(shared) = session.docs.get_mut(&id) {
        // what was written here in between comes back with what this
        // member brings along
        let edits = line_edits(&doc.rope().to_string(), &shared.text());
        doc.apply_remote_edits(&edits);
        shared.attach(doc);
    }
}

/// Once a frame.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if !std::mem::replace(&mut app.collab.channels.loaded, true) {
        match read() {
            Ok(list) => app.collab.channels.list = list,
            Err(e) => app.collab.channels.problem = e,
        }
        // the list of an earlier version is encrypted now
        #[cfg(not(target_arch = "wasm32"))]
        sealed::upgrade(&app.collab.channels.list);
        let first = app.collab.channels.list.iter().find(|k| k.at_start);
        if let Some(id) = first.map(|k| k.channel.id) {
            enter(app, ctx, id);
        }
    }
    if app.collab.channels.live.is_some() {
        meet(app, ctx);
        // it looks for the others by the clock
        ctx.request_repaint_after(Duration::from_millis(500));
    }
    show(app, ctx);
}

fn meet(app: &mut App, ctx: &egui::Context) {
    let notes = notes_tab(app).map(|i| crate::views::document_index(app, i));
    let Some(live) = &mut app.collab.channels.live else {
        return;
    };
    if let Some(i) = notes {
        live.meanwhile(&app.tabs[i].doc);
    }
    let mut news = live.poll();
    live.mend();
    if news.contains(&News::Again) {
        call::again(app);
        screen::again(app, Place::Channel);
    }
    if news.contains(&News::Notes) {
        attach_notes(app);
    }
    if app
        .collab
        .channels
        .live()
        .is_some_and(|l| l.notes().is_some())
    {
        swapped(app, |app| {
            sync(app, ctx);
            if app.collab.session.is_some() {
                cursors(app, ctx);
            }
        });
    }
    let notes = notes_tab(app).map(|i| crate::views::document_index(app, i));
    let doc = notes.map(|i| &mut app.tabs[i].doc);
    if let Some(live) = &mut app.collab.channels.live {
        news.extend(live.settle(doc));
    }
    post(app);
    let mut kept = false;
    for n in news {
        match n {
            News::Joined(name) => {
                let text = crate::said!("{name} is in {}", title(app));
                app.notify(ctx, text);
            }
            News::Left(name) => {
                let text = crate::said!("{name} left {}", title(app));
                app.notify(ctx, text);
            }
            News::Called(who, on) => call::called(app, ctx, Place::Channel, who, on),
            News::Screened(who, on) => screen::event(app, ctx, Place::Channel, who, on),
            News::Tiles(who, n, tiles) => screen::tiles(app, Place::Channel, who, n, tiles),
            News::Posted(who) => {
                let people = app.collab.channels.live().and_then(|l| l.session());
                let person = people.and_then(|s| s.people.get(&who));
                let shown = person.and_then(|p| Some((&p.info.name, p.posting.as_ref()?)));
                if let Some((name, p)) = shown {
                    let text = crate::said!("{name} shares {} in {}", p.about, title(app));
                    app.notify(ctx, text);
                }
            }
            News::Applied(name) => {
                let text = format!("{name} wants to join {}", title(app));
                app.notify(ctx, text);
            }
            News::Waiting => {
                let text = format!("Waiting for somebody in {} to let you in", title(app));
                app.notify(ctx, text);
            }
            News::Admitted => {
                let text = format!("You were let into {}", title(app));
                app.notify(ctx, text);
            }
            News::Keep => kept = true,
            News::Again | News::Notes => {}
            News::Out(why) => {
                leave(app);
                app.notify(ctx, why.clone());
                app.collab.channels.problem = why;
                return;
            }
        }
    }
    if kept {
        keep_live(app);
    }
}

fn title(app: &App) -> String {
    let live = app.collab.channels.live();
    live.map_or(String::new(), |l| format!("#{}", l.channel.name))
}

/// Shows the session here to the channel, as long as that is wanted.
fn post(app: &mut App) {
    let ours = app.collab.session.as_ref().filter(|s| s.is_host());
    let ch = &mut app.collab.channels;
    ch.showing &= ours.is_some();
    let due = ch.posted.is_none_or(|t| t.elapsed() >= POST_EVERY);
    let Some(live) = &mut ch.live else {
        return;
    };
    let Some(s) = ours.filter(|_| ch.showing) else {
        ch.posted = None;
        return live.post(None);
    };
    if !due {
        return;
    }
    ch.posted = Some(Instant::now());
    let mut names: Vec<String> = s.folder().map(|f| f.name.clone()).into_iter().collect();
    names.extend(
        s.docs
            .iter()
            .filter(|(id, _)| !s.is_quiet(**id))
            .map(|(_, d)| d.info.name.clone()),
    );
    let more = names.len().saturating_sub(1);
    let first = names.into_iter().next().unwrap_or("documents".into());
    let first: String = first.chars().take(28).collect();
    let about = match more {
        0 => first,
        n => crate::said!("{first} and {n} more"),
    };
    // what the channel shows is always one that works
    if s.invitation_expired() {
        s.extend_invitation();
    }
    live.post(s.invite().map(|i| Posting {
        invitation: i.to_string(),
        about,
    }));
}

/// Shares the current document in a session of its own, for the channel.
pub(super) fn share_here(app: &mut App, ctx: &egui::Context) {
    if app.collab.session.is_none() {
        let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
        if unshareable(app, index).is_empty() && guard::ask(app, index, Waiting::Channel) {
            return;
        }
        let relay = app
            .collab
            .channels
            .live()
            .and_then(|l| l.channel.relay.clone());
        let options = Options {
            name: app.collab.name.clone(),
            can_edit: true,
            internet: relay.is_some(),
            relay,
            lifetime: app.collab.lifetime(),
        };
        match Session::host(&options, wake(ctx)) {
            Ok(s) => app.collab.session = Some(s),
            Err(e) => {
                app.collab.channels.problem = format!("Sharing could not start: {e}");
                return;
            }
        }
        share_tab(app, ctx, app.active);
        if app.collab.open.is_empty() {
            app.collab.session = None;
            let why = std::mem::take(&mut app.collab.problem);
            app.collab.channels.problem = why;
            return;
        }
    }
    app.collab.channels.showing = true;
    app.collab.channels.posted = None;
}

pub fn status_text(app: &App) -> Option<(String, String)> {
    let live = app.collab.channels.live()?;
    let name = title(app);
    let n = live.session().map_or(0, |s| s.people.len());
    let text = match n {
        _ if live.code().is_some() => format!("{name}: waiting to be let in…"),
        _ if !live.is_in() => format!("{name}: looking for the others…"),
        0 => crate::said!("{name}: only you"),
        n => format!("{name}: {} people", n + 1),
    };
    Some((text, format!("#+{n}")))
}

// ----- the window ----------------------------------------------------------

enum Action {
    Create,
    Add,
    Enter([u8; 16]),
    Leave,
    Copy([u8; 16]),
    AtStart([u8; 16], bool),
    Delete([u8; 16]),
    Notes,
    Share,
    Show(bool),
    Join(String),
    Remove(PersonId),
    /// The same for somebody who is not there now.
    RemoveAway(Key),
    /// How long invitations last, in minutes.
    Lifetime(u64),
    /// Takes back the invitations made so far.
    Void,
    /// Gives a channel of an earlier version member keys.
    Close([u8; 16]),
    Call(call::Action),
    Screen(screen::Action),
}

fn show(app: &mut App, ctx: &egui::Context) {
    if !app.collab.channels.window {
        return;
    }
    app.collab.load();
    let id = egui::Id::unique("nex_channels");
    let mut open = !crate::os_window::escaped(ctx, id);
    let mut action = None;
    egui::Window::new("Channels")
        .id(id)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(480.0)
        .default_pos(ctx.content_rect().center() - egui::vec2(240.0, 240.0))
        .show(ctx, |ui| {
            ui.set_width(crate::narrow::width(ui.ctx(), 480.0));
            let most = (ctx.content_rect().height() - 90.0).max(200.0);
            egui::ScrollArea::vertical()
                .max_height(most)
                .show(ui, |ui| content(app, ui, &mut action));
        });
    app.collab.channels.window = open;
    if let Some(a) = action {
        act(app, ctx, a);
    }
}

fn act(app: &mut App, ctx: &egui::Context, action: Action) {
    let ch = &mut app.collab.channels;
    ch.problem.clear();
    match action {
        Action::Create => {
            let relay = ch.new_relay.trim();
            let parsed = Relay::parse(relay);
            if !relay.is_empty() && parsed.is_none() {
                ch.problem = "This is not the address of a relay: it looks like \
                              wss://relay.example.com"
                    .into();
                return;
            }
            let channel = Channel::new(&ch.new_name, parsed, &app.collab.name);
            ch.new_name.clear();
            ch.fold = true;
            let id = channel.id;
            change(app, |list| {
                list.push(Kept {
                    channel,
                    at_start: false,
                });
            });
            enter(app, ctx, id);
        }
        Action::Add => {
            let Some(channel) = Channel::parse(&ch.invitation) else {
                ch.problem = "This is not a whole invitation: it is one long line that starts \
                              with notepadex-channel:"
                    .into();
                return;
            };
            ch.invitation.clear();
            ch.fold = true;
            let id = channel.id;
            // the notes and the rest as they are now
            leave(app);
            let mut fits = true;
            change(app, |list| {
                match list.iter_mut().find(|k| k.channel.id == id) {
                    Some(k) => fits = k.channel.renew(channel),
                    None => list.push(Kept {
                        channel,
                        at_start: false,
                    }),
                }
            });
            if !fits {
                app.collab.channels.problem = "This invitation is from before the channel \
                                               began to ask who joins: ask for a new one."
                    .into();
                return;
            }
            enter(app, ctx, id);
        }
        Action::Enter(id) => enter(app, ctx, id),
        Action::Leave => {
            leave(app);
        }
        Action::Copy(id) => {
            let lifetime = app.collab.lifetime();
            let ch = &mut app.collab.channels;
            let live = ch.live.as_mut().filter(|l| l.channel.id == id);
            let line = match live {
                Some(l) => Some(l.invite(lifetime)),
                // of an earlier version: it is the same one all the time
                None => {
                    let kept = ch.list.iter_mut().find(|k| k.channel.id == id);
                    kept.map(|k| k.channel.invite(lifetime))
                }
            };
            if let Some(line) = line {
                ctx.copy_text(line);
                ch.copied = Some((id, ctx.input(|i| i.time) + 3.0));
            }
            keep_live(app);
        }
        Action::Lifetime(minutes) => {
            app.collab.minutes = minutes;
            app.collab.store();
        }
        Action::Void => {
            if let Some(l) = &mut ch.live {
                l.void_invitations();
            }
            keep_live(app);
        }
        Action::Close(id) if ch.closing != Some(id) => ch.closing = Some(id),
        Action::Close(id) => {
            ch.closing = None;
            // the notes as they are now
            leave(app);
            app.collab.load();
            let name = app.collab.name.clone();
            change(app, |list| {
                if let Some(k) = list.iter_mut().find(|k| k.channel.id == id) {
                    k.channel.close_to_strangers(&name);
                }
            });
            enter(app, ctx, id);
        }
        Action::AtStart(id, on) => change(app, |list| {
            for k in list {
                // one at a time
                k.at_start = if k.channel.id == id {
                    on
                } else {
                    k.at_start && !on
                };
            }
        }),
        Action::Delete(id) if ch.deleting != Some(id) => ch.deleting = Some(id),
        Action::Delete(id) => {
            ch.deleting = None;
            if ch.is_live(&id) {
                leave(app);
            }
            change(app, |list| list.retain(|k| k.channel.id != id));
        }
        Action::Notes => show_notes(app),
        Action::Share => share_here(app, ctx),
        Action::Show(on) => {
            ch.showing = on;
            ch.posted = None;
        }
        Action::Join(invitation) => {
            app.collab.invitation = invitation;
            app.collab.problem.clear();
            super::join(app, ctx);
            // one window in the place of the other
            app.collab.window = true;
            app.collab.channels.window = false;
        }
        Action::Remove(id) => {
            if let Some(l) = &mut ch.live {
                l.remove(id);
            }
        }
        Action::RemoveAway(key) => {
            if let Some(l) = &mut ch.live {
                l.remove_member(key);
            }
            keep_live(app);
        }
        Action::Call(a) => call::act(app, ctx, Place::Channel, a),
        Action::Screen(a) => screen::act(app, ctx, Place::Channel, a),
    }
}

fn content(app: &mut App, ui: &mut egui::Ui, action: &mut Option<Action>) {
    let now = ui.input(|i| i.time);
    if app.collab.channels.list.is_empty() {
        ui.add(
            egui::Label::new(
                "A channel is a place where the same people meet again: to talk, to write notes \
                 together and to show each other what they work on. It needs no account and no \
                 server. Whoever comes first opens it, and it goes on until the last one leaves. \
                 Somebody new gets in once a member lets them in.",
            )
            .wrap(),
        );
        ui.separator();
    }
    let list: Vec<(Channel, bool)> = app
        .collab
        .channels
        .list
        .iter()
        .map(|k| (k.channel.clone(), k.at_start))
        .collect();
    for (c, at_start) in &list {
        ui.push_id(c.id, |ui| row(app, ui, c, *at_start, now, action));
    }
    if !list.is_empty() {
        ui.separator();
    }
    if !app.collab.channels.problem.is_empty() {
        ui.colored_label(ui.visuals().error_fg_color, &app.collab.channels.problem);
        ui.separator();
    }
    ui.add_enabled_ui(app.collab.channels.live.is_none(), |ui| {
        ui.horizontal(|ui| {
            let l = ui.label("Your name:");
            ui.add(
                egui::TextEdit::singleline(&mut app.collab.name)
                    .hint_text("as the others see it")
                    .char_limit(40)
                    .desired_width(crate::narrow::field(ui.ctx(), 220.0)),
            )
            .labelled_by(l.id);
        });
    });
    let first = list.is_empty();
    let ch = &mut app.collab.channels;
    let fold = std::mem::take(&mut ch.fold).then_some(false);
    egui::CollapsingHeader::new("New channel")
        .default_open(first)
        .open(fold)
        .show(ui, |ui| {
            egui::Grid::new("new_channel")
                .num_columns(2)
                .show(ui, |ui| {
                    let l = ui.label("Name:");
                    ui.add(
                        egui::TextEdit::singleline(&mut ch.new_name)
                            .char_limit(40)
                            .desired_width(crate::narrow::field(ui.ctx(), 300.0)),
                    )
                    .labelled_by(l.id);
                    ui.end_row();
                    let l = ui.label("Relay:");
                    ui.add(
                        egui::TextEdit::singleline(&mut ch.new_relay)
                            .hint_text("wss://… (optional)")
                            .char_limit(200)
                            .desired_width(crate::narrow::field(ui.ctx(), 300.0)),
                    )
                    .labelled_by(l.id);
                    ui.end_row();
                });
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Without a relay, the members have to be on one network or VPN. A relay \
                         is a small program that you run yourself; it cannot read or hear what \
                         it passes on.",
                    )
                    .weak(),
                )
                .wrap(),
            );
            let ready = !ch.new_name.trim().is_empty();
            if ui
                .add_enabled(ready, egui::Button::new("Create Channel"))
                .clicked()
            {
                *action = Some(Action::Create);
            }
        });
    egui::CollapsingHeader::new("Add a channel you were invited to")
        .default_open(first)
        .open(fold)
        .show(ui, |ui| {
            let l = ui.label("Paste the invitation you got:");
            ui.add(
                egui::TextEdit::multiline(&mut ch.invitation)
                    .hint_text("notepadex-channel:…")
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(l.id);
            let ready = !ch.invitation.trim().is_empty();
            if ui
                .add_enabled(ready, egui::Button::new("Add Channel"))
                .clicked()
            {
                *action = Some(Action::Add);
            }
        });
}

/// A channel in the list, with everything in it when one is there.
fn row(
    app: &App,
    ui: &mut egui::Ui,
    c: &Channel,
    at_start: bool,
    now: f64,
    action: &mut Option<Action>,
) {
    let ch = &app.collab.channels;
    let live = ch.live.as_ref().filter(|l| l.channel.id == c.id);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("# {}", c.name)).strong().size(15.0));
        if let Some(l) = live.filter(|l| !l.is_in()) {
            ui.busy();
            ui.weak(if c.is_asking() {
                match l.code() {
                    Some(_) => "Waiting to be let in…",
                    None => "Looking for somebody who lets you in…",
                }
            } else if l.session().is_some() {
                "Looking for the others…"
            } else {
                "The channel is moving…"
            });
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if live.is_some() {
                if ui.button("Leave").clicked() {
                    *action = Some(Action::Leave);
                }
            } else {
                let b = ui.add_enabled(c.can_enter(), egui::Button::new("Enter"));
                let b = b.on_disabled_hover_text("You need a new invitation to this channel");
                if b.clicked() {
                    *action = Some(Action::Enter(c.id));
                }
            }
            ui.menu_button("More ▾", |ui| {
                let mut on = at_start;
                if ui
                    .checkbox(&mut on, "Enter When NotepadEX Starts")
                    .clicked()
                {
                    *action = Some(Action::AtStart(c.id, on));
                    ui.close();
                }
                if ui.button("Delete from This List…").clicked() {
                    *action = Some(Action::Delete(c.id));
                    ui.close();
                }
            });
            if ch.copied.is_some_and(|(id, t)| id == c.id && t > now) {
                ui.label("✔ Copied");
            } else if !c.is_asking() {
                let on = c.is_open_to_all() || live.is_some_and(|l| l.is_in());
                let b = ui.add_enabled(on, egui::Button::new("Copy Invitation"));
                let b = b.on_disabled_hover_text("Enter the channel to invite somebody");
                if b.clicked() {
                    *action = Some(Action::Copy(c.id));
                }
            }
        });
    });
    if ch.deleting == Some(c.id) {
        ui.horizontal(|ui| {
            ui.label("Delete it here, with your copy of its notes? The others keep it.");
            if ui.button("Delete").clicked() {
                *action = Some(Action::Delete(c.id));
            }
        });
    }
    if c.is_open_to_all() {
        open_to_all(app, ui, c, action);
    }
    if let Some(code) = live.and_then(|l| l.code()) {
        let text = format!(
            "Your code is {code}. Those in the channel see it next to your name, and can ask you \
             for it."
        );
        ui.add(egui::Label::new(text).wrap());
    }
    if let Some(l) = live.filter(|l| l.is_in()) {
        ui.indent("inside", |ui| inside(app, ui, l, action));
    }
}

/// What there is to know of a channel of an earlier version.
fn open_to_all(app: &App, ui: &mut egui::Ui, c: &Channel, action: &mut Option<Action>) {
    let text = if c.is_own() {
        "Made with an earlier version: everybody who has the invitation can come in, and nobody \
         is asked."
    } else {
        "Made with an earlier version: everybody who has the invitation can come in, and nobody \
         is asked. Whoever made the channel can change that."
    };
    ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
    if !c.is_own() {
        return;
    }
    if app.collab.channels.closing == Some(c.id) {
        let text = "The other members need this version of NotepadEX and a new invitation then. \
                    The notes stay.";
        ui.add(egui::Label::new(text).wrap());
        if ui.button("Change the Channel").clicked() {
            *action = Some(Action::Close(c.id));
        }
    } else if ui.button("Ask Before Anybody Joins…").clicked() {
        *action = Some(Action::Close(c.id));
    }
}

/// How long invitations last, and those that are out there.
fn invitations(app: &App, ui: &mut egui::Ui, live: &Live, action: &mut Option<Action>) {
    let Some(g) = &live.channel.guard else {
        return;
    };
    ui.horizontal(|ui| {
        let l = ui.label("Invitations expire after:");
        let now = app.collab.minutes;
        let shown = super::LIFETIMES.iter().find(|l| l.0 == now);
        egui::ComboBox::from_id_salt("channel_lifetime")
            .selected_text(shown.map_or("", |l| l.1))
            .show_ui(ui, |ui| {
                for (minutes, name) in super::LIFETIMES {
                    if ui.selectable_label(minutes == now, name).clicked() {
                        *action = Some(Action::Lifetime(minutes));
                    }
                }
            })
            .response
            .labelled_by(l.id);
    });
    if let Some(left) = g.tickets_left() {
        ui.horizontal(|ui| {
            let left = super::span(left.as_secs().div_ceil(60));
            ui.weak(format!("Those sent so far work for {left} more."));
            let hint = "Whoever has one cannot ask to be let in any more. The members stay.";
            if ui.button("Take Them Back").on_hover_text(hint).clicked() {
                *action = Some(Action::Void);
            }
        });
    }
}

/// The members who are not here now.
fn away(ui: &mut egui::Ui, live: &Live, action: &mut Option<Action>) {
    let away = live.away();
    if away.is_empty() {
        return;
    }
    egui::CollapsingHeader::new(format!("Not here now ({})", away.len()))
        .id_salt("away")
        .show(ui, |ui| {
            for (key, name) in away {
                ui.push_id(key, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(name);
                        let root = live.channel.guard.as_ref().is_some_and(|g| g.root() == key);
                        if root {
                            ui.weak("made the channel");
                        }
                        if live.channel.is_own() {
                            let right = egui::Layout::right_to_left(egui::Align::Center);
                            ui.with_layout(right, |ui| {
                                if ui.button("Remove").on_hover_text(REMOVE).clicked() {
                                    *action = Some(Action::RemoveAway(key));
                                }
                            });
                        }
                    });
                });
            }
        });
}

const REMOVE: &str = "Sends this person away for good. Invitations sent before let nobody in any \
                      more, and the other members stay.";
const REMOVE_EARLIER: &str = "Sends this person away for good. Members who are not here now need \
                              a new invitation then.";

fn inside(app: &App, ui: &mut egui::Ui, live: &Live, action: &mut Option<Action>) {
    let Some(s) = live.session() else {
        return;
    };
    let relay = live.channel.relay.as_ref().map(|r| r.name());
    match (live.through(), relay) {
        (Through::Closed(why), Some(relay)) => {
            ui.weak(format!(
                "The relay {relay} cannot be used: {why}. Trying again…"
            ));
        }
        (Through::Asking, Some(relay)) => {
            ui.weak(format!("Connecting to the relay {relay}…"));
        }
        _ => {}
    }
    ui.horizontal(|ui| {
        call::dot(app, ui, s.me);
        ui.label(format!("{} (you)", s.name));
    });
    let owner = live.channel.is_own();
    let hint = match live.channel.is_open_to_all() {
        true => REMOVE_EARLIER,
        false => REMOVE,
    };
    for (id, p) in &s.people {
        ui.push_id(id, |ui| {
            ui.horizontal(|ui| {
                call::dot(app, ui, *id);
                ui.label(&p.info.name);
                if p.doc.is_some() {
                    ui.weak("in the notes");
                }
                call::badge(app, ui, Place::Channel, *id, p.call);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if owner && ui.button("Remove").on_hover_text(hint).clicked() {
                        *action = Some(Action::Remove(*id));
                    }
                    if p.call.is_some() {
                        call::silence(app, ui, Place::Channel, *id, &mut |a| {
                            *action = Some(Action::Call(a))
                        });
                    }
                });
            });
            screen::offer(app, ui, Place::Channel, *id, p.screen, &mut |a| {
                *action = Some(Action::Screen(a))
            });
            if let Some(posting) = &p.posting {
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    ui.label(crate::said!("shares {}", posting.about));
                    let free = app.collab.session.is_none();
                    let b = ui.add_enabled(free, egui::Button::new("Join"));
                    let b = b.on_disabled_hover_text("Leave the session you are in first");
                    if b.clicked() {
                        *action = Some(Action::Join(posting.invitation.clone()));
                    }
                });
            }
        });
    }
    if s.people.is_empty() {
        ui.weak("Nobody else is here yet.");
    }
    away(ui, live, action);
    ui.add_space(4.0);
    call::bar(app, ui, Place::Channel, &mut |a| {
        *action = Some(Action::Call(a))
    });
    screen::bar(app, ui, Place::Channel, &mut |a| {
        *action = Some(Action::Screen(a))
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui
            .button("Open Notes")
            .on_hover_text("Everybody in the channel can write in them")
            .clicked()
        {
            *action = Some(Action::Notes);
        }
        let hosting = app.collab.session.as_ref().map(|s| s.is_host());
        match hosting {
            None => {
                let doc = app.tabs[app.active.min(app.tabs.len() - 1)].name();
                let doc: String = doc.chars().take(30).collect();
                let notes = is_notes(app, app.active);
                let b = egui::Button::new(crate::said!("Share \"{doc}\" Here"));
                if ui.add_enabled(!notes, b).clicked() {
                    *action = Some(Action::Share);
                }
            }
            Some(true) => {
                let mut on = app.collab.channels.showing;
                if ui
                    .checkbox(&mut on, "Show what I share to this channel")
                    .clicked()
                {
                    *action = Some(Action::Show(on));
                }
            }
            Some(false) => {}
        }
    });
    invitations(app, ui, live, action);
}
