//! A session as one participant sees it: the shared documents, the people
//! in it and the way to the hub. The person who shares has one too, with
//! the hub in the same process.

use crate::hub::{Control, Hub};
use crate::members::{self, Guard, Key};
use crate::shared::{Damaged, Shared};
use crate::wire::*;
use crate::{Internet, Invite, Meeting, Relay, Through, Wake};
use nex_core::Document;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
#[cfg(target_arch = "wasm32")]
pub use web::{Ear, VoiceLine};

#[cfg(not(target_arch = "wasm32"))]
pub use native::{answers, Ear, VoiceLine};
#[cfg(not(target_arch = "wasm32"))]
use native::{connect, Kept, Out};
#[cfg(target_arch = "wasm32")]
use {crate::relay::connect, crate::relay::Out};

/// What a session that is shared keeps open: its place at the relay.
#[cfg(target_arch = "wasm32")]
type Kept = Option<crate::relay::Registration>;

/// Something for the one who shows a screen, which goes past the interface
/// like the voices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    /// Whether anybody looks at it.
    Wanted(bool),
    /// The hub has one more message of [`VoiceLine::show`].
    Took,
    /// The connection is another one: nothing sent before counts.
    Again,
}

/// The same for the web app, which has one thread.
#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    use crate::hub::Line;
    use crate::relay::{Link, Out};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    type Hears = Box<dyn Fn(PersonId, Vec<u8>)>;
    type Cues = Box<dyn Fn(Cue)>;

    /// Where the voices of the others go. (What gets them must not call the
    /// session or the hub, which may be at work.)
    #[derive(Clone, Default)]
    pub struct Ear {
        voices: Rc<RefCell<Option<Hears>>>,
        cues: Rc<RefCell<Option<Cues>>>,
    }

    impl Ear {
        pub(crate) fn hear(&self, from: PersonId, piece: Vec<u8>) {
            if let Some(hears) = self.voices.borrow().as_ref() {
                hears(from, piece);
            }
        }

        pub(crate) fn cue(&self, cue: Cue) {
            if let Some(tell) = self.cues.borrow().as_ref() {
                tell(cue);
            }
        }
    }

    enum Way {
        Hub(Line),
        Link(Link),
    }

    /// The way voices and screens take past the interface: a page in the
    /// background draws no frames.
    #[derive(Clone, Default)]
    pub struct VoiceLine {
        out: Rc<RefCell<Option<Way>>>,
        ear: Ear,
        screen: Rc<Cell<Option<ScreenInfo>>>,
    }

    impl VoiceLine {
        fn send(&self, m: ToHub) {
            match self.out.borrow().as_ref() {
                Some(Way::Hub(hub)) => hub.control(Control::Message(m)),
                Some(Way::Link(link)) => link.send(m),
                None => {}
            }
        }

        /// Sends a piece of one's own voice to those in the call.
        pub fn say(&self, piece: Vec<u8>) {
            self.send(ToHub::Voice(piece));
        }

        /// Hands what the others say to `hears`, or to nobody.
        pub fn listen(&self, hears: Option<Hears>) {
            *self.ear.voices.borrow_mut() = hears;
        }

        /// Shows a screen of this size, or none any more.
        pub fn set_screen(&self, screen: Option<ScreenInfo>) {
            if self.screen.replace(screen) != screen {
                self.send(ToHub::Screen(screen));
            }
        }

        pub(super) fn screen(&self) -> Option<ScreenInfo> {
            self.screen.get()
        }

        /// Sends what changed on it.
        pub fn show(&self, screen: u32, tiles: Vec<Tile>) {
            self.send(ToHub::Tiles(screen, tiles));
        }

        /// Hands what the one who shows a screen has to know to `tell`.
        pub fn cues(&self, tell: Option<Cues>) {
            *self.ear.cues.borrow_mut() = tell;
        }

        pub(crate) fn ear(&self) -> Ear {
            self.ear.clone()
        }

        pub(super) fn through_hub(&self, hub: Line) {
            *self.out.borrow_mut() = Some(Way::Hub(hub));
        }

        pub(super) fn through_link(&self, out: &Out) {
            *self.out.borrow_mut() = Some(Way::Link(out.link()));
        }

        pub(super) fn hang_up(&self) {
            *self.out.borrow_mut() = None;
        }
    }
}

pub(crate) const CLOSED: &str = "The connection was closed.";
const NOT_A_MEMBER: &str = "Whoever answers there is no member of this channel.";

/// Hands on what goes past the interface, and returns the rest.
pub(crate) fn past(ear: &Ear, m: ToPeer) -> Option<ToPeer> {
    match m {
        ToPeer::Voice(from, piece) => ear.hear(from, piece),
        ToPeer::Wanted(yes) => ear.cue(Cue::Wanted(yes)),
        ToPeer::Took => ear.cue(Cue::Took),
        m => return Some(m),
    }
    None
}

/// How long somebody whose connection dropped tries to get back.
const RETRY: Duration = Duration::from_secs(170);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Joining for the first time.
    Connecting,
    Live,
    /// The connection dropped; editing goes on.
    Reconnecting,
    /// Over, and why.
    Ended(String),
}

/// How a session is shared.
#[derive(Debug, Clone)]
pub struct Options {
    /// The name the others see.
    pub name: String,
    /// The others can edit, not only watch.
    pub can_edit: bool,
    /// Ask the router to let people on the internet in.
    pub internet: bool,
    /// Lets those in who cannot connect directly, and the web app.
    pub relay: Option<Relay>,
    /// How long an invitation lets people in.
    pub lifetime: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub info: PersonInfo,
    /// The document they are in, and their selections there.
    pub doc: Option<DocId>,
    pub sels: Vec<Sel>,
    /// They take part in the voice call.
    pub call: Option<CallInfo>,
    /// The session they show to the channel.
    pub posting: Option<Posting>,
    /// The screen they show.
    pub screen: Option<ScreenInfo>,
}

impl Person {
    fn new(info: PersonInfo) -> Person {
        Person {
            info,
            doc: None,
            sels: Vec::new(),
            call: None,
            posting: None,
            screen: None,
        }
    }
}

/// What happened since the last [`Session::poll`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A document is there to be opened ([`Session::open`]).
    Opened(DocId),
    /// A document is no longer shared.
    Closed(DocId),
    /// Another folder is shared ([`Session::project`]), its files changed,
    /// or it is no longer shared.
    Project,
    /// What came of [`Session::ask`].
    Answered(u32, Answer),
    /// To the one who shares: somebody asks for something in the shared
    /// folder ([`Session::answer`]).
    Asked(PersonId, u32, Ask),
    /// Somebody takes part in the voice call, or no longer.
    Called(PersonId, bool),
    /// Somebody shows a session to the channel, or no longer.
    Posted(PersonId),
    /// Somebody shows a screen, or no longer. With one's own number, it is
    /// not taken: there are too many.
    Screened(PersonId, bool),
    /// What changed on the screen with this number of the person one looks
    /// at ([`Session::see`]). Say [`Session::seen`] for each.
    Tiles(PersonId, u32, Vec<Tile>),
    /// A document is another file of the shared folder now: it was renamed.
    Renamed(DocId),
    /// A terminal is shared ([`Session::terminal`]), changed, or is no
    /// longer shared.
    Terminal,
    /// What the shared terminal writes.
    Output(Vec<u8>),
    /// To the one who shares: somebody wants to see the terminal
    /// ([`Session::show_terminal`]).
    Watches(PersonId),
    /// The same: somebody types in it.
    Typed(PersonId, Vec<u8>),
    /// The same: somebody with this name wants to be let in
    /// ([`Session::knocks`]).
    Knocked(String),
    /// The one who shares is being asked whether to let one in.
    Waiting,
    // of channels, for crate::channel
    Marked(DocId, Version),
    Brought(Notes),
    Reach(Vec<std::net::IpAddr>),
    Rekeyed(Keys),
    /// Something is known of who belongs to the channel.
    Know(members::State),
    /// Somebody wants to be let into the channel ([`Session::applicants`]).
    Applied(Applicant),
    Joined(String),
    Left(String),
    /// The session is live (again).
    Connected,
    Lost,
    Ended(String),
}

pub(crate) enum Net {
    /// Connected, whether that is through the relay, and the hash of the
    /// connection.
    Up(Out, bool, [u8; 32]),
    Message(ToPeer),
    Down,
    Failed(String),
}

enum Side {
    Host {
        hub: Hub,
        inbox: mpsc::Receiver<ToPeer>,
        internet: Arc<Mutex<Internet>>,
        /// Where people meet the hub when they cannot connect directly.
        meeting: Option<Meeting>,
        through: Arc<Mutex<Through>>,
        _kept: Kept,
    },
    Guest {
        invite: Invite,
        net: mpsc::Receiver<Net>,
        out: Option<Out>,
        /// The connection goes through the relay.
        relayed: bool,
        /// Tells the connecting threads that nobody waits for them.
        cancel: Arc<AtomicBool>,
        token: Option<[u8; 16]>,
    },
    Over,
}

pub struct Session {
    side: Side,
    pub state: State,
    pub me: PersonId,
    pub name: String,
    pub can_edit: bool,
    /// The one who shares lets the others edit.
    others_edit: bool,
    pub people: BTreeMap<PersonId, Person>,
    pub docs: BTreeMap<DocId, Shared>,
    /// Who waits to be let in, for the one who shares: the first one
    /// first, with the names they gave.
    knocks: Vec<(KnockId, String)>,
    /// Waits for the one who shares to let one in.
    waiting: bool,
    /// The shared folder, for a guest.
    pub project: Option<Arc<ProjectInfo>>,
    /// The documents that are files of the shared folder, and whether they
    /// open only for those who ask.
    located: BTreeMap<DocId, (String, bool)>,
    next_ask: u32,
    /// The terminal that is shared.
    terminal: Option<TerminalInfo>,
    folder: Option<crate::project::Folder>,
    next_doc: DocId,
    cursor: (Option<DocId>, Vec<Sel>),
    wake: Wake,
    /// Of a channel: it does not wait for a connection that dropped.
    channel: bool,
    /// How one takes part in the voice call.
    call: Option<CallInfo>,
    voice: VoiceLine,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    reached: bool,
    /// Who one is in the channel, and whom the hub may be. Nothing it says
    /// counts before it proved that ([`Session::hub_key`]).
    guard: Option<Guard>,
    hash: [u8; 32],
    hub_key: Option<Key>,
    /// Of those who are there.
    keys: BTreeMap<PersonId, Key>,
    applicants: Vec<Applicant>,
}

impl Session {
    /// Starts sharing; the documents follow with [`Session::share`]. The
    /// web app needs a relay for it.
    pub fn host(options: &Options, wake: Wake) -> std::io::Result<Session> {
        let setup = crate::hub::Setup {
            name: &options.name,
            can_edit: options.can_edit,
            secret: crate::secure::random(),
            lifetime: Some(options.lifetime),
            port: crate::hub::PORT,
            channel: None,
            guard: None,
        };
        let key = crate::secure::random();
        Session::start(options, setup, key, None, VoiceLine::default(), wake)
    }

    /// The same, for a hub set up in some other way.
    pub(crate) fn start(
        options: &Options,
        setup: crate::hub::Setup,
        key: [u8; 32],
        yields: Option<crate::relay::Yields>,
        voice: VoiceLine,
        wake: Wake,
    ) -> std::io::Result<Session> {
        let (out, inbox) = mpsc::channel();
        let channel = setup.channel.is_some();
        let hub_key = setup.guard.as_ref().map(Guard::key);
        let hub = Hub::start(setup, out, voice.ear(), wake.clone())?;
        voice.through_hub(hub.line());
        // (a channel that moved here)
        if let Some(screen) = voice.screen() {
            hub.control(Control::Message(ToHub::Screen(Some(screen))));
        }
        voice.ear().cue(Cue::Again);
        let internet = Arc::new(Mutex::new(Internet::Off));
        #[cfg(not(target_arch = "wasm32"))]
        let opening = options.internet.then(|| {
            *internet.lock().unwrap() = Internet::Asking;
            let (told, wake) = (internet.clone(), wake.clone());
            crate::reach::open(hub.port(), move |i| {
                *told.lock().unwrap() = i;
                wake();
            })
        });
        let through = Arc::new(Mutex::new(Through::Off));
        let registration = options.relay.as_ref().map(|relay| {
            *through.lock().unwrap() = Through::Asking;
            let (told, wake) = (through.clone(), wake.clone());
            hub.register(relay, key, yields, move |t| {
                *told.lock().unwrap() = t;
                wake();
            })
        });
        Ok(Session {
            side: Side::Host {
                hub,
                inbox,
                internet,
                meeting: options.relay.clone().map(|r| Meeting::new(r, &key)),
                through,
                #[cfg(not(target_arch = "wasm32"))]
                _kept: (opening, registration.into_iter().collect()),
                #[cfg(target_arch = "wasm32")]
                _kept: registration,
            },
            state: State::Live,
            me: HOST,
            channel,
            reached: false,
            call: None,
            voice,
            name: clean_name(&options.name, "Host"),
            can_edit: true,
            others_edit: options.can_edit,
            people: BTreeMap::new(),
            docs: BTreeMap::new(),
            knocks: Vec::new(),
            waiting: false,
            project: None,
            located: BTreeMap::new(),
            next_ask: 0,
            terminal: None,
            folder: None,
            next_doc: 1,
            cursor: (None, Vec::new()),
            wake,
            guard: None,
            hash: [0; 32],
            hub_key,
            keys: BTreeMap::new(),
            applicants: Vec::new(),
        })
    }

    /// Joins the session of an invitation. It is live once
    /// [`Event::Connected`] arrives.
    pub fn join(invite: Invite, name: &str, wake: Wake) -> Session {
        let patience = Duration::from_secs(12);
        let voice = VoiceLine::default();
        Session::connect(invite, name, patience, false, None, voice, wake)
    }

    pub(crate) fn connect(
        invite: Invite,
        name: &str,
        patience: Duration,
        channel: bool,
        guard: Option<Guard>,
        voice: VoiceLine,
        wake: Wake,
    ) -> Session {
        let cancel = Arc::new(AtomicBool::new(false));
        let net = connect(
            invite.clone(),
            patience,
            cancel.clone(),
            voice.clone(),
            wake.clone(),
        );
        Session {
            side: Side::Guest {
                invite,
                net,
                out: None,
                relayed: false,
                cancel,
                token: None,
            },
            state: State::Connecting,
            me: 0,
            channel,
            reached: false,
            call: None,
            voice,
            name: clean_name(name, "Guest"),
            can_edit: false,
            others_edit: false,
            people: BTreeMap::new(),
            docs: BTreeMap::new(),
            knocks: Vec::new(),
            waiting: false,
            project: None,
            located: BTreeMap::new(),
            next_ask: 0,
            terminal: None,
            folder: None,
            next_doc: 1,
            cursor: (None, Vec::new()),
            wake,
            guard,
            hash: [0; 32],
            hub_key: None,
            keys: BTreeMap::new(),
            applicants: Vec::new(),
        }
    }

    pub fn is_host(&self) -> bool {
        matches!(self.side, Side::Host { .. })
    }

    /// Whether the one who shares, which is here, lets the others edit.
    pub fn others_can_edit(&self) -> bool {
        self.others_edit
    }

    pub fn is_over(&self) -> bool {
        matches!(self.state, State::Ended(_))
    }

    /// The invitation to give to others (only the one who shares has it).
    pub fn invite(&self) -> Option<Invite> {
        let Side::Host {
            hub,
            internet,
            meeting,
            ..
        } = &self.side
        else {
            return None;
        };
        #[cfg(not(target_arch = "wasm32"))]
        let local = crate::reach::local_addresses();
        #[cfg(target_arch = "wasm32")]
        let local: Vec<std::net::IpAddr> = Vec::new();
        let mut addresses: Vec<_> = local.into_iter().map(|ip| (ip, hub.port())).collect();
        if let Internet::Open(a) = *internet.lock().unwrap() {
            addresses.push((a.ip(), a.port()));
        }
        Some(Invite {
            secret: hub.secret(),
            addresses,
            meeting: meeting.clone(),
        })
    }

    /// Has the invitation let people in for its whole time from now on: it
    /// is about to be sent to somebody. One that has expired stays so, and
    /// a new one takes its place.
    pub fn extend_invitation(&self) {
        if let Side::Host { hub, .. } = &self.side {
            match self.invitation_expired() {
                true => hub.new_secret(),
                false => hub.extend_invitation(),
            }
        }
    }

    /// Makes a new invitation: those sent so far let nobody in any more.
    pub fn new_invitation(&self) {
        if let Side::Host { hub, .. } = &self.side {
            hub.new_secret();
        }
    }

    /// How long the invitation still lets people in; None: for good, or
    /// there is none here.
    pub fn invitation_left(&self) -> Option<Duration> {
        match &self.side {
            Side::Host { hub, .. } => hub.invitation_left(),
            _ => None,
        }
    }

    pub fn invitation_expired(&self) -> bool {
        self.invitation_left().is_some_and(|l| l.is_zero())
    }

    /// Who waits to be let in ([`Session::admit`]), with the names they
    /// gave: the first one first.
    pub fn knocks(&self) -> &[(KnockId, String)] {
        &self.knocks
    }

    /// Lets in somebody who waits for it, or sends them away.
    pub fn admit(&mut self, id: KnockId, yes: bool) {
        if let Side::Host { hub, .. } = &self.side {
            hub.control(Control::Admit(id, yes));
            self.knocks.retain(|k| k.0 != id);
        }
    }

    /// Whether the one who shares is being asked to let one in.
    pub fn is_waiting(&self) -> bool {
        self.waiting && self.state == State::Connecting
    }

    // ----- channels whose members have keys -------------------------------

    /// The key of the member who has the channel open, once proved.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn hub_key(&self) -> Option<Key> {
        self.hub_key
    }

    /// The key of somebody who is there.
    pub fn key_of(&self, id: PersonId) -> Option<Key> {
        self.keys.get(&id).copied()
    }

    /// Who waits to be let into the channel.
    pub fn applicants(&self) -> &[Applicant] {
        &self.applicants
    }

    /// The code that those who can let one in see next to one's name.
    pub fn code(&self) -> Option<String> {
        let g = self.guard.as_ref().filter(|_| self.is_waiting())?;
        Some(members::code(&self.hash, &g.key()))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn answered(&mut self, id: KnockId) {
        self.applicants.retain(|a| a.id != id);
    }

    /// What people may come with now.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn admit_with(&self, guard: &Guard) {
        if let Side::Host { hub, .. } = &self.side {
            hub.admit_with(guard);
        }
    }

    /// Lets people in at another room of the relay as well, where members
    /// look who were away when the channel moved.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn also_at(&mut self, relay: &Relay, key: [u8; 32]) {
        if let Side::Host { hub, _kept, .. } = &mut self.side {
            _kept.1.push(hub.register(relay, key, None, |_| {}));
        }
    }

    /// Whether people can join through the relay.
    pub fn through(&self) -> Through {
        match &self.side {
            Side::Host { through, .. } => through.lock().unwrap().clone(),
            _ => Through::Off,
        }
    }

    /// The relay that the invitation names, or that the connection goes
    /// through.
    pub fn relay(&self) -> Option<&Relay> {
        let meeting = match &self.side {
            Side::Host { meeting, .. } => meeting.as_ref(),
            Side::Guest {
                invite,
                relayed: true,
                ..
            } => invite.meeting.as_ref(),
            _ => None,
        };
        meeting.map(|m| &m.relay)
    }

    /// Whether people on the internet can join.
    pub fn internet(&self) -> Internet {
        match &self.side {
            Side::Host { internet, .. } => internet.lock().unwrap().clone(),
            _ => Internet::Off,
        }
    }

    pub fn port(&self) -> Option<u16> {
        match &self.side {
            Side::Host { hub, .. } => Some(hub.port()),
            _ => None,
        }
    }

    // ----- the person who shares ------------------------------------------

    /// Shares a document with everybody in the session.
    pub fn share(&mut self, info: DocInfo, doc: &Document) -> Option<DocId> {
        self.share_at(info, doc, None)
    }

    /// The same. With its path in the shared folder it opens only for
    /// those who ask for it.
    pub fn share_at(
        &mut self,
        info: DocInfo,
        doc: &Document,
        path: Option<String>,
    ) -> Option<DocId> {
        let Side::Host { hub, .. } = &self.side else {
            return None;
        };
        let id = self.next_doc;
        self.next_doc += 1;
        let base = doc.rope().to_string();
        let mut shared = Shared::new(id, info.clone(), self.me, &base);
        shared.attach(doc);
        let state = DocState {
            id,
            info,
            base: Some(base),
            ops: Vec::new(),
            version: Vec::new(),
        };
        hub.control(Control::Share(state, path.clone()));
        if let Some(path) = path {
            self.located.insert(id, (path, true));
        }
        self.docs.insert(id, shared);
        Some(id)
    }

    pub fn unshare(&mut self, id: DocId) {
        // (the notes of a channel are nobody's to take away)
        if self.channel {
            return;
        }
        if let Side::Host { hub, .. } = &self.side {
            hub.control(Control::Unshare(id));
            self.docs.remove(&id);
            self.located.remove(&id);
        }
    }

    /// Tells where a document shared by itself is in the shared folder.
    pub fn locate(&mut self, id: DocId, path: String) {
        if let Side::Host { hub, .. } = &self.side {
            hub.control(Control::Locate(id, path.clone()));
            self.located.insert(id, (path, false));
        }
    }

    /// The same for a file that got another name: it opens for those it
    /// opened for before.
    pub fn relocate(&mut self, id: DocId, path: String) {
        let Some(place) = self.located.get_mut(&id) else {
            return;
        };
        place.0 = path.clone();
        if let Some(d) = self.docs.get_mut(&id) {
            d.info.name = clean_file_name(&path);
        }
        if let Side::Host { hub, .. } = &self.side {
            hub.control(Control::Locate(id, path));
        }
    }

    /// The documents that are files of the shared folder, and where.
    pub fn located(&self) -> impl Iterator<Item = (DocId, &str)> {
        self.located.iter().map(|(id, (p, _))| (*id, p.as_str()))
    }

    /// Shares a terminal, or changes what is said of it; with None it is
    /// taken back, and what the others type from then on goes nowhere.
    pub fn share_terminal(&mut self, terminal: Option<TerminalInfo>) {
        if let Side::Host { hub, .. } = &self.side {
            if self.terminal != terminal {
                hub.control(Control::Terminal(terminal.clone()));
                self.terminal = terminal;
            }
        }
    }

    /// What is on terminal `id`, for somebody who asked, or anew for all
    /// who watch it. What it writes after that goes to them too.
    pub fn show_terminal(&self, id: u32, to: Option<PersonId>, screen: Vec<u8>) {
        if let Side::Host { hub, .. } = &self.side {
            hub.control(Control::Screen(id, to, screen));
        }
    }

    /// Passes on what a shared terminal writes, from the thread that reads
    /// it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn terminal_line(&self) -> Option<impl Fn(u32, &[u8]) + Send + 'static> {
        let Side::Host { hub, .. } = &self.side else {
            return None;
        };
        let line = hub.line();
        Some(move |id, bytes: &[u8]| line.control(Control::Output(id, bytes.to_vec())))
    }

    /// Shares the names of the files in `root`; the files themselves are
    /// handed out when somebody asks ([`Event::Asked`]).
    pub fn share_folder(&mut self, root: &std::path::Path) -> std::io::Result<()> {
        if let Side::Host { hub, .. } = &self.side {
            self.folder = Some(crate::project::Folder::share(
                root,
                hub.line(),
                self.wake.clone(),
            )?);
        }
        Ok(())
    }

    /// Stops that. The files of it that are open stay shared.
    pub fn unshare_folder(&mut self) {
        if let (Side::Host { hub, .. }, Some(_)) = (&self.side, self.folder.take()) {
            hub.control(Control::Project(None));
        }
    }

    /// The folder that is shared from here.
    pub fn folder(&self) -> Option<&crate::project::Folder> {
        self.folder.as_ref()
    }

    /// Searches the shared folder for somebody; the answers go to them as
    /// they come. `open` has the text of files that are being edited, by
    /// their paths in the folder.
    pub fn search(
        &mut self,
        person: PersonId,
        ask: u32,
        query: &Query,
        open: std::collections::HashMap<String, String>,
    ) {
        match &mut self.folder {
            Some(f) => f.search(person, ask, query, open),
            None => self.answer(
                person,
                ask,
                Answer::Failed("No folder is shared any more.".into()),
            ),
        }
    }

    pub fn stop_search(&mut self, person: PersonId) {
        if let Some(f) = &mut self.folder {
            f.stop_search(person);
        }
    }

    /// Answers what somebody asked for.
    pub fn answer(&self, to: PersonId, ask: u32, answer: Answer) {
        if let Side::Host { hub, .. } = &self.side {
            hub.control(Control::Answer(to, ask, answer));
        }
    }

    /// Sends somebody away. The invitation changes with it, so that they
    /// cannot come back with the old one.
    pub fn remove(&mut self, id: PersonId) {
        if let Side::Host { hub, .. } = &self.side {
            hub.new_secret();
            hub.control(Control::Remove(id));
            self.people.remove(&id);
        }
    }

    /// Tells everybody in a channel that they have this version of a
    /// document ([`Event::Marked`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn mark(&self, id: DocId) {
        if let Side::Host { hub, .. } = &self.side {
            hub.control(Control::Mark(id));
        }
    }

    /// Shares a text that is in no document here.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn share_text(&mut self, info: DocInfo, text: &str) -> Option<DocId> {
        let id = self.share(info, &Document::from_text(text))?;
        if let Some(d) = self.docs.get_mut(&id) {
            let _ = d.sync_closed();
        }
        Some(id)
    }

    /// Changes a document that is not open here.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn rewrite(&mut self, id: DocId, edits: &crate::shared::Edits) {
        let op = self.docs.get_mut(&id).and_then(|d| d.rewrite(edits));
        if let Some(op) = op {
            self.send(ToHub::Op(id, op));
        }
    }

    // ----- everybody ------------------------------------------------------

    /// Takes part in the voice call, or no longer. What is said goes over
    /// [`Session::voice`].
    pub fn set_call(&mut self, call: Option<CallInfo>) {
        if std::mem::replace(&mut self.call, call) != call {
            self.send(ToHub::Call(call));
        }
    }

    pub fn call(&self) -> Option<CallInfo> {
        self.call
    }

    /// Looks at the screen that somebody shows, or at none.
    pub fn see(&self, who: Option<PersonId>) {
        self.send(ToHub::See(who));
    }

    /// One more [`Event::Tiles`] is on the screen here: only then do more
    /// follow.
    pub fn seen(&self) {
        self.send(ToHub::Seen);
    }

    /// The way for voices and screens.
    pub fn voice(&self) -> VoiceLine {
        self.voice.clone()
    }

    /// Somebody answered, whether they let one in or not.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn reached(&self) -> bool {
        self.reached
    }

    /// Of a channel, whose documents are nobody's own.
    pub fn is_channel(&self) -> bool {
        self.channel
    }

    /// Whether the computer that passes everything on can do calls.
    pub fn is_live(&self) -> bool {
        self.state == State::Live
    }

    /// Asks the one who shares for something in the shared folder; the
    /// answer has the number returned. None when there is no connection.
    pub fn ask(&mut self, ask: Ask) -> Option<u32> {
        if self.is_host() || self.state != State::Live || self.project.is_none() {
            return None;
        }
        self.next_ask += 1;
        self.send(ToHub::Ask(self.next_ask, ask));
        Some(self.next_ask)
    }

    /// The terminal that is shared.
    pub fn terminal(&self) -> Option<&TerminalInfo> {
        self.terminal.as_ref()
    }

    /// Asks to see the terminal somebody else shares.
    pub fn watch_terminal(&self) {
        if !self.is_host() && self.terminal.is_some() {
            self.send(ToHub::Watch);
        }
    }

    /// Whether one may type in the terminal somebody else shares.
    pub fn can_type(&self) -> bool {
        self.can_edit && self.is_live() && self.terminal.as_ref().is_some_and(|t| t.typing)
    }

    /// Types in it.
    pub fn type_in_terminal(&self, keys: &[u8]) {
        if !self.is_host() && self.can_type() {
            for some in keys.chunks(MAX_TYPED) {
                self.send(ToHub::Type(some.to_vec()));
            }
        }
    }

    /// Where a document is in the shared folder.
    pub fn path(&self, id: DocId) -> Option<&str> {
        self.located.get(&id).map(|(p, _)| p.as_str())
    }

    /// The document that is this file of the shared folder.
    pub fn at_path(&self, path: &str) -> Option<DocId> {
        self.located
            .iter()
            .find(|(id, (p, _))| p == path && self.docs.contains_key(id))
            .map(|(id, _)| *id)
    }

    /// Whether a document was shared as a file of the folder, and not by
    /// itself.
    pub fn is_quiet(&self, id: DocId) -> bool {
        self.located.get(&id).is_some_and(|(_, quiet)| *quiet)
    }

    pub(crate) fn send(&self, m: ToHub) {
        match &self.side {
            Side::Host { hub, .. } => hub.control(Control::Message(m)),
            Side::Guest { out: Some(out), .. } if self.state == State::Live => {
                let _ = out.send(m);
            }
            _ => {}
        }
    }

    /// Leaves the session; for the one who shares, ends it for all.
    pub fn leave(&mut self) {
        self.leave_with(None);
    }

    pub(crate) fn leave_with(&mut self, why: Option<&'static str>) {
        if let (Side::Host { hub, .. }, Some(why)) = (&self.side, why) {
            hub.control(Control::End(why));
        }
        self.voice.hang_up();
        self.folder = None;
        self.project = None;
        self.terminal = None;
        match std::mem::replace(&mut self.side, Side::Over) {
            // dropping the hub says goodbye
            Side::Host { .. } | Side::Over => {}
            Side::Guest { out, cancel, .. } => {
                cancel.store(true, Ordering::Relaxed);
                if let Some(out) = out {
                    let _ = out.send(ToHub::Bye);
                }
            }
        }
        self.people.clear();
        self.knocks.clear();
        self.applicants.clear();
        if !self.is_over() {
            self.state = State::Ended(String::new());
        }
    }

    fn end(&mut self, why: String, events: &mut Vec<Event>) {
        self.state = State::Ended(why.clone());
        self.leave();
        events.push(Event::Ended(why));
    }

    /// Brings a shared document and the text everybody has together: call
    /// it for every open one before a frame draws it. True when `doc` was
    /// changed by others.
    pub fn sync(&mut self, id: DocId, doc: &mut Document) -> Result<bool, Damaged> {
        let can_edit = self.can_edit;
        let Some(shared) = self.docs.get_mut(&id) else {
            return Ok(false);
        };
        let (op, changed) = shared.sync(doc, can_edit)?;
        if let Some(op) = op {
            self.send(ToHub::Op(id, op));
        }
        Ok(changed)
    }

    /// Tells the others where one is: the document and the selections in
    /// it (byte offsets of anchor and caret, the main one first). Call it
    /// after [`Session::sync`]. True when it was moved here, and not
    /// only along with the text around it.
    pub fn set_cursor(&mut self, at: Option<(DocId, Vec<(usize, usize)>)>) -> bool {
        let moved = match (&at, self.cursor.0) {
            (Some((id, sels)), Some(old)) if *id == old => {
                let was = self.places(old, &self.cursor.1);
                !was.iter().eq(sels.iter().take(256))
            }
            (at, old) => at.is_some() || old.is_some(),
        };
        let cursor = match at {
            Some((id, sels)) => match self.docs.get(&id) {
                Some(d) => (
                    Some(id),
                    sels.iter().take(256).map(|&(a, c)| d.sel(a, c)).collect(),
                ),
                None => (None, Vec::new()),
            },
            None => (None, Vec::new()),
        };
        if cursor != self.cursor {
            self.cursor = cursor.clone();
            self.send(ToHub::Cursor(cursor.0, cursor.1));
        }
        moved
    }

    fn places(&self, id: DocId, sels: &[Sel]) -> Vec<(usize, usize)> {
        let Some(d) = self.docs.get(&id) else {
            return Vec::new();
        };
        sels.iter()
            .filter_map(|s| Some((d.offset(&s.anchor)?, d.offset(&s.caret)?)))
            .collect()
    }

    /// The selections of a person in document `id`: byte offsets of
    /// anchor and caret, the main one first.
    pub fn selections(&self, person: &Person, id: DocId) -> Vec<(usize, usize)> {
        if person.doc != Some(id) {
            return Vec::new();
        }
        self.places(id, &person.sels)
    }

    /// Takes in what arrived.
    pub fn poll(&mut self) -> Vec<Event> {
        if let Some(f) = &mut self.folder {
            f.watched(!self.people.is_empty());
            #[cfg(target_arch = "wasm32")]
            f.poll();
        }
        let mut events = Vec::new();
        loop {
            let m = match &mut self.side {
                Side::Over => break,
                Side::Host { inbox, .. } => match inbox.try_recv() {
                    Ok(m) => m,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.end("Sharing stopped unexpectedly.".into(), &mut events);
                        break;
                    }
                },
                Side::Guest { net, .. } => match net.try_recv() {
                    Ok(Net::Message(m)) => m,
                    Ok(Net::Up(tx, relayed, hash)) => {
                        self.hash = hash;
                        self.up(tx, relayed);
                        continue;
                    }
                    Ok(Net::Failed(why)) => {
                        self.end(why, &mut events);
                        break;
                    }
                    Ok(Net::Down) | Err(mpsc::TryRecvError::Disconnected) => {
                        self.down(&mut events);
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                },
            };
            self.message(m, &mut events);
        }
        events
    }

    fn up(&mut self, tx: Out, through_relay: bool) {
        let Side::Guest {
            out,
            relayed,
            token,
            ..
        } = &mut self.side
        else {
            return;
        };
        self.reached = true;
        *relayed = through_relay;
        if let Some(g) = &self.guard {
            let _ = tx.send(ToHub::Prove(g.prove(&self.hash, false)));
        }
        let _ = tx.send(ToHub::Hello {
            protocol: PROTOCOL,
            name: self.name.clone(),
            resume: token.map(|token| Resume {
                token,
                docs: self.docs.iter().map(|(id, d)| (*id, d.seen())).collect(),
            }),
        });
        self.voice.through_link(&tx);
        *out = Some(tx);
    }

    fn down(&mut self, events: &mut Vec<Event>) {
        let Side::Guest {
            invite,
            net,
            out,
            cancel,
            token,
            ..
        } = &mut self.side
        else {
            return;
        };
        *out = None;
        self.voice.hang_up();
        if token.is_none() || self.channel {
            return self.end(CLOSED.into(), events);
        }
        *net = connect(
            invite.clone(),
            RETRY,
            cancel.clone(),
            self.voice.clone(),
            self.wake.clone(),
        );
        if self.state == State::Live {
            events.push(Event::Lost);
        }
        self.state = State::Reconnecting;
    }

    fn message(&mut self, m: ToPeer, events: &mut Vec<Event>) {
        let known = self.guard.is_none() || self.hub_key.is_some();
        let harmless = matches!(
            m,
            ToPeer::Know(..) | ToPeer::Waiting | ToPeer::Ended(_) | ToPeer::Ping
        );
        if !known && !harmless {
            return self.end(NOT_A_MEMBER.into(), events);
        }
        match m {
            ToPeer::Know(proof, state) => {
                if let (Some(g), Some(p)) = (&mut self.guard, proof) {
                    g.merge(state.clone().signed_only());
                    if !(g.check(&p, &self.hash, true) && g.has(&p.key) && g.is_member()) {
                        return self.end(NOT_A_MEMBER.into(), events);
                    }
                    self.hub_key = Some(p.key);
                }
                events.push(Event::Know(match self.hub_key {
                    Some(_) => state,
                    None => state.signed_only(),
                }));
            }
            ToPeer::Who(keys) => self.keys = keys.into_iter().collect(),
            ToPeer::Asking(all) => {
                for a in all.iter().filter(|a| !self.applicants.contains(a)) {
                    events.push(Event::Applied(a.clone()));
                }
                self.applicants = all;
            }
            ToPeer::Welcome {
                you,
                token: mine,
                can_edit,
                people,
                docs,
            } => {
                self.me = you;
                self.can_edit = can_edit;
                if let Side::Guest { token, .. } = &mut self.side {
                    *token = Some(mine);
                }
                self.people = people
                    .into_iter()
                    .map(|info| (info.id, Person::new(info)))
                    .collect();
                let gone: Vec<DocId> = self
                    .docs
                    .keys()
                    .filter(|id| !docs.contains(id))
                    .copied()
                    .collect();
                for id in gone {
                    self.docs.remove(&id);
                    self.located.remove(&id);
                    events.push(Event::Closed(id));
                }
                self.state = State::Live;
                self.cursor = (None, Vec::new());
                if self.call.is_some() {
                    self.send(ToHub::Call(self.call));
                }
                if let Some(screen) = self.voice.screen() {
                    self.send(ToHub::Screen(Some(screen)));
                }
                self.voice.ear().cue(Cue::Again);
                events.push(Event::Connected);
            }
            ToPeer::Opened(d) => match (d.base, self.docs.get_mut(&d.id)) {
                (Some(base), _) => {
                    let info = DocInfo {
                        name: clean_file_name(&d.info.name),
                        ..d.info
                    };
                    let mut shared = Shared::new(d.id, info, self.me, &base);
                    d.ops.into_iter().for_each(|op| shared.receive(op));
                    if shared.sync_closed().is_err() {
                        return self.damaged(events);
                    }
                    self.docs.insert(d.id, shared);
                    if !self.is_quiet(d.id) {
                        events.push(Event::Opened(d.id));
                    }
                }
                // back after a lost connection: each side gets what it
                // missed
                (None, Some(shared)) => {
                    d.ops.into_iter().for_each(|op| shared.receive(op));
                    for op in shared.mine_since(&d.version) {
                        self.send(ToHub::Op(d.id, op));
                    }
                }
                (None, None) => {}
            },
            ToPeer::Project(p) => {
                self.project = p.map(|p| Arc::new(clean_project(p)));
                events.push(Event::Project);
            }
            ToPeer::Folders(empty) => {
                if let Some(p) = &mut self.project {
                    Arc::make_mut(p).empty = clean_paths(empty);
                    events.push(Event::Project);
                }
            }
            ToPeer::Located(id, path, quiet) => {
                let old = self.located.insert(id, (path.clone(), quiet));
                if old.is_some_and(|(p, _)| p != path) {
                    if let Some(d) = self.docs.get_mut(&id) {
                        d.info.name = clean_file_name(&path);
                        events.push(Event::Renamed(id));
                    }
                }
            }
            ToPeer::Terminal(t) => {
                let t = t.map(|t| TerminalInfo {
                    name: clean_name(&t.name, "Terminal"),
                    // (what somebody sends must not take all the memory)
                    rows: t.rows.clamp(1, 500),
                    cols: t.cols.clamp(2, 1000),
                    ..t
                });
                self.terminal = t;
                events.push(Event::Terminal);
            }
            ToPeer::Output(bytes) => events.push(Event::Output(bytes)),
            ToPeer::Watches(who) => {
                if self.is_host() {
                    events.push(Event::Watches(who));
                }
            }
            ToPeer::Waiting => {
                self.waiting = true;
                events.push(Event::Waiting);
            }
            ToPeer::Knocks(all) => {
                if self.is_host() {
                    for (_, name) in all.iter().filter(|k| !self.knocks.contains(k)) {
                        events.push(Event::Knocked(name.clone()));
                    }
                    self.knocks = all;
                }
            }
            ToPeer::Typed(who, keys) => {
                if self.is_host() {
                    events.push(Event::Typed(who, keys));
                }
            }
            ToPeer::Answer(n, answer) => events.push(Event::Answered(n, answer)),
            ToPeer::Asked(who, n, ask) => {
                if self.is_host() {
                    events.push(Event::Asked(who, n, ask));
                }
            }
            ToPeer::Closed(id) => {
                self.located.remove(&id);
                if self.docs.remove(&id).is_some() {
                    events.push(Event::Closed(id));
                }
            }
            ToPeer::Person(info) => {
                let new = !self.people.contains_key(&info.id);
                if new {
                    events.push(Event::Joined(info.name.clone()));
                }
                let p = self
                    .people
                    .entry(info.id)
                    .or_insert_with(|| Person::new(info.clone()));
                p.info = info;
            }
            ToPeer::Left(id) => {
                if let Some(p) = self.people.remove(&id) {
                    if p.call.is_some() {
                        events.push(Event::Called(id, false));
                    }
                    if p.screen.is_some() {
                        events.push(Event::Screened(id, false));
                    }
                    events.push(Event::Left(p.info.name));
                }
            }
            ToPeer::Op(id, op) => {
                if let Some(d) = self.docs.get_mut(&id) {
                    d.receive(op);
                }
            }
            ToPeer::Cursor(id, doc, sels) => {
                if let Some(p) = self.people.get_mut(&id) {
                    (p.doc, p.sels) = (doc, sels);
                }
            }
            ToPeer::Ended(why) => self.end(why, events),
            ToPeer::Ping => {}
            ToPeer::Call(id, call) => {
                if let Some(p) = self.people.get_mut(&id) {
                    if p.call.is_some() != call.is_some() {
                        events.push(Event::Called(id, call.is_some()));
                    }
                    p.call = call;
                }
            }
            // these go past here (VoiceLine)
            ToPeer::Voice(..) | ToPeer::Wanted(_) | ToPeer::Took => {}
            ToPeer::Screen(id, screen) => {
                let screen = screen.filter(ScreenInfo::is_sane);
                if id == self.me {
                    events.push(Event::Screened(id, screen.is_some()));
                } else if let Some(p) = self.people.get_mut(&id) {
                    if p.screen.is_some() != screen.is_some() {
                        events.push(Event::Screened(id, screen.is_some()));
                    }
                    p.screen = screen;
                }
            }
            ToPeer::Tiles(id, screen, tiles) => events.push(Event::Tiles(id, screen, tiles)),
            ToPeer::Posted(id, posting) => {
                if let Some(p) = self.people.get_mut(&id) {
                    p.posting = posting;
                    events.push(Event::Posted(id));
                }
            }
            ToPeer::Marked(id, version) => events.push(Event::Marked(id, version)),
            ToPeer::Brought(_, notes) => events.push(Event::Brought(notes)),
            ToPeer::Reach(all) => events.push(Event::Reach(all)),
            ToPeer::Rekeyed(keys) => events.push(Event::Rekeyed(keys)),
        }
    }

    /// The session cannot go on: somebody sent what does not fit.
    pub fn damaged(&mut self, events: &mut Vec<Event>) {
        self.end(
            "The session ended because of an edit that did not fit the document.".into(),
            events,
        );
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.leave();
    }
}

/// Connections with threads: straight to the hub, or through the relay.
#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use crate::hub::Line;
    use crate::relay::{self, Pipe, Registration};
    use crate::secure::{self, Wire};
    use crate::{link, reach};
    use std::net::TcpStream;
    use std::time::Instant;

    pub type Out = mpsc::Sender<ToHub>;
    type Hears = Box<dyn Fn(PersonId, Vec<u8>) + Send>;

    type Cues = Box<dyn Fn(Cue) + Send>;

    /// Where the voices of the others go, on any thread.
    #[derive(Clone, Default)]
    pub struct Ear {
        voices: Arc<Mutex<Option<Hears>>>,
        cues: Arc<Mutex<Option<Cues>>>,
    }

    impl Ear {
        pub(crate) fn hear(&self, from: PersonId, piece: Vec<u8>) {
            if let Some(hears) = self.voices.lock().unwrap().as_ref() {
                hears(from, piece);
            }
        }

        pub(crate) fn cue(&self, cue: Cue) {
            if let Some(tell) = self.cues.lock().unwrap().as_ref() {
                tell(cue);
            }
        }
    }

    enum Way {
        Hub(Line),
        Link(Out),
    }

    /// The way voices take past the interface, which may be busy. It stays
    /// the same when the connection is a new one.
    #[derive(Clone, Default)]
    pub struct VoiceLine {
        out: Arc<Mutex<Option<Way>>>,
        ear: Ear,
        screen: Arc<Mutex<Option<ScreenInfo>>>,
    }

    impl VoiceLine {
        fn send(&self, m: ToHub) {
            match self.out.lock().unwrap().as_ref() {
                Some(Way::Hub(hub)) => hub.control(Control::Message(m)),
                Some(Way::Link(out)) => {
                    let _ = out.send(m);
                }
                None => {}
            }
        }

        /// Sends a piece of one's own voice to those in the call.
        pub fn say(&self, piece: Vec<u8>) {
            self.send(ToHub::Voice(piece));
        }

        /// Shows a screen of this size, or none any more.
        pub fn set_screen(&self, screen: Option<ScreenInfo>) {
            let old = std::mem::replace(&mut *self.screen.lock().unwrap(), screen);
            if old != screen {
                self.send(ToHub::Screen(screen));
            }
        }

        pub(super) fn screen(&self) -> Option<ScreenInfo> {
            *self.screen.lock().unwrap()
        }

        /// Sends what changed on it.
        pub fn show(&self, screen: u32, tiles: Vec<Tile>) {
            self.send(ToHub::Tiles(screen, tiles));
        }

        /// Hands what the one who shows a screen has to know to `tell`.
        pub fn cues(&self, tell: Option<Cues>) {
            *self.ear.cues.lock().unwrap() = tell;
        }

        /// Hands what the others say to `hears`, or to nobody.
        pub fn listen(&self, hears: Option<Hears>) {
            *self.ear.voices.lock().unwrap() = hears;
        }

        pub(crate) fn ear(&self) -> Ear {
            self.ear.clone()
        }

        pub(super) fn through_hub(&self, hub: Line) {
            *self.out.lock().unwrap() = Some(Way::Hub(hub));
        }

        pub(super) fn through_link(&self, out: &Out) {
            *self.out.lock().unwrap() = Some(Way::Link(out.clone()));
        }

        pub(super) fn hang_up(&self) {
            *self.out.lock().unwrap() = None;
        }
    }

    /// The port on the router and the place at the relay.
    pub type Kept = (Option<reach::Opening>, Vec<Registration>);

    /// How long the direct ways are tried before the relay is, too.
    const HEAD_START: Duration = Duration::from_secs(2);

    /// The most that a direct way may take.
    const DIRECT: Duration = Duration::from_secs(8);

    /// Connects in the background, trying again for `patience`.
    pub fn connect(
        invite: Invite,
        patience: Duration,
        cancel: Arc<AtomicBool>,
        voice: VoiceLine,
        wake: Wake,
    ) -> mpsc::Receiver<Net> {
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("collab-connect".into())
            .spawn(move || {
                let start = Instant::now();
                let mut pause = Duration::from_millis(300);
                loop {
                    let why = match dial(&invite, patience.min(DIRECT)) {
                        Ok((halves, relayed)) => {
                            if cancel.load(Ordering::Relaxed) {
                                return;
                            }
                            let hash = halves.0.hash();
                            // the way out is known before anything comes in
                            let (ready, go) = mpsc::channel::<()>();
                            let go = Mutex::new(Some(go));
                            let (events, woken) = (tx.clone(), wake.clone());
                            let ear = voice.ear();
                            let link = link::start(
                                halves,
                                || ToHub::Ping,
                                move |m| {
                                    if let Some(go) = go.lock().unwrap().take() {
                                        let _ = go.recv();
                                    }
                                    let Some(m) = m.map(|m| past(&ear, m)) else {
                                        let _ = events.send(Net::Down);
                                        return woken();
                                    };
                                    let Some(m) = m else {
                                        return;
                                    };
                                    let _ = events.send(Net::Message(m));
                                    woken();
                                },
                            );
                            match link {
                                Ok(link) => {
                                    let _ = tx.send(Net::Up(link, relayed, hash));
                                    drop(ready);
                                    wake();
                                    return;
                                }
                                Err(e) => e.to_string(),
                            }
                        }
                        Err(why) => why,
                    };
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    if start.elapsed() + pause > patience {
                        let _ = tx.send(Net::Failed(why));
                        wake();
                        return;
                    }
                    std::thread::sleep(pause);
                    pause = (pause * 2).min(Duration::from_secs(8));
                }
            });
        rx
    }

    /// Why there is no connection.
    enum Miss {
        Nobody,
        /// Somebody answered who does not take the invitation.
        Refused,
        Relay(String),
    }

    /// Looks whether somebody lets people in with this invitation.
    pub fn answers(invite: &Invite) -> bool {
        dial(invite, Duration::from_secs(3)).is_ok()
    }

    /// Tries every address of the invitation at once, and the relay when
    /// none of them answers soon; the first way that works is taken.
    /// Also tells whether that is the relay.
    fn dial(invite: &Invite, direct: Duration) -> Result<(secure::Halves, bool), String> {
        let (tx, rx) = mpsc::channel();
        let begin = |way: Box<dyn FnOnce() -> Result<(secure::Halves, bool), Miss> + Send>| {
            let tx = tx.clone();
            std::thread::Builder::new()
                .name("collab-dial".into())
                .spawn(move || {
                    let _ = tx.send(way());
                })
                .is_ok()
        };
        let secret = invite.secret;
        let mut trying = 0;
        for to in invite.sockets() {
            trying += usize::from(begin(Box::new(move || {
                let stream = TcpStream::connect_timeout(&to, direct).map_err(|_| Miss::Nobody)?;
                secure::connect(Wire::Tcp(stream), &secret)
                    .map(|halves| (halves, false))
                    .map_err(|_| Miss::Refused)
            })));
        }
        let start = Instant::now();
        let mut meeting = invite.meeting.clone();
        let (mut refused, mut trouble) = (false, None);
        while trying > 0 || meeting.is_some() {
            let wait = HEAD_START.saturating_sub(start.elapsed());
            if trying == 0 || wait.is_zero() {
                if let Some(m) = meeting.take() {
                    trying += usize::from(begin(Box::new(move || {
                        through(&m, &secret).map(|halves| (halves, true))
                    })));
                    continue;
                }
            }
            let result = match meeting {
                Some(_) => match rx.recv_timeout(wait) {
                    Ok(r) => r,
                    Err(_) => continue,
                },
                None => rx.recv().expect("this function has a sender, too"),
            };
            trying -= 1;
            match result {
                Ok(connected) => return Ok(connected),
                Err(Miss::Nobody) => {}
                Err(Miss::Refused) => refused = true,
                Err(Miss::Relay(why)) => trouble = Some(why),
            }
        }
        Err(match trouble {
            // an address of the invitation may be another computer here:
            // what the relay says counts for more
            Some(why) => why,
            None if refused => "The invitation is no longer valid: ask for a new one.".into(),
            None => "Nobody answers: the session may be over, or a firewall or router is in \
                     the way."
                .into(),
        })
    }

    fn through(meeting: &Meeting, secret: &secure::Secret) -> Result<secure::Halves, Miss> {
        let pipe = relay::join(meeting).map_err(|why| {
            Miss::Relay(format!(
                "Nobody answers directly, and the relay {} cannot be used: {why}.",
                meeting.relay.name()
            ))
        })?;
        let closed = pipe.closed();
        secure::connect(Wire::Relay(pipe), secret).map_err(|_| match Pipe::refusal(&closed) {
            Some(why) => Miss::Relay(why.into()),
            None => Miss::Refused,
        })
    }
}
