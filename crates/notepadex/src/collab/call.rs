//! Voice calls (crate nex_voice) with those in the session or the channel:
//! joining and leaving, who speaks, and the sound devices. In the web app
//! the browser has the microphone, and there are no channels.

use super::wake;
use crate::app::App;
use egui::{Color32, RichText};
use nex_collab::wire::{CallInfo, PersonId};
use nex_collab::{Session, VoiceLine};
use nex_voice::{Call, Chime, Device};
use std::collections::BTreeSet;
use std::sync::mpsc::{channel, Receiver};

/// What the chosen microphone and loudspeakers are kept in.
const CONFIG: &str = "voice.json";

/// Whom one talks to, or shows a screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub enum Place {
    Session,
    Channel,
}

impl Place {
    /// The people there, while there is such a place.
    pub fn session(self, app: &App) -> Option<&Session> {
        match self {
            Place::Session => app.collab.session.as_ref(),
            #[cfg(not(target_arch = "wasm32"))]
            Place::Channel => app.collab.channels.live().and_then(|l| l.session()),
            #[cfg(target_arch = "wasm32")]
            Place::Channel => None,
        }
    }

    /// The way that voices and screens take to them.
    pub fn line(self, app: &App) -> Option<VoiceLine> {
        match self {
            Place::Session => app.collab.session.as_ref().map(|s| s.voice()),
            #[cfg(not(target_arch = "wasm32"))]
            Place::Channel => app.collab.channels.live().map(|l| l.voice()),
            #[cfg(target_arch = "wasm32")]
            Place::Channel => None,
        }
    }

    /// One is there no longer. (A channel that moves has no session for a
    /// moment.)
    pub fn is_gone(self, app: &App) -> bool {
        self.line(app).is_none()
    }

    /// Its name in a sentence.
    pub fn title(self, app: &App) -> String {
        #[cfg(not(target_arch = "wasm32"))]
        if let (Place::Channel, Some(l)) = (self, app.collab.channels.live()) {
            return crate::said!("the channel \"{}\"", l.channel.name);
        }
        let _ = app;
        "the session".into()
    }
}

struct Active {
    place: Place,
    call: Call,
    info: CallInfo,
}

#[derive(Default)]
pub struct Calls {
    active: Option<Active>,
    /// Those who are not played here.
    quiet: BTreeSet<PersonId>,
    /// The ids of the devices; empty: the system's choice.
    microphone: String,
    speaker: String,
    loaded: bool,
    /// The devices there are, once somebody asked.
    devices: Option<(Vec<Device>, Vec<Device>)>,
    looking: Option<Receiver<(Vec<Device>, Vec<Device>)>>,
    problem: String,
}

pub enum Action {
    Toggle,
    Mute,
    Deafen,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Quiet(PersonId, bool),
    Look,
    Devices(String, String),
}

impl Calls {
    pub fn is_on(&self) -> bool {
        self.active.is_some()
    }

    fn at(&self, place: Place) -> Option<&Active> {
        self.active.as_ref().filter(|a| a.place == place)
    }

    fn load(&mut self) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let stored = crate::app::read_config(CONFIG)
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .unwrap_or_default();
        let text = |key: &str| stored[key].as_str().unwrap_or_default().to_string();
        (self.microphone, self.speaker) = (text("microphone"), text("speaker"));
    }

    fn store(&self) {
        let v = serde_json::json!({ "microphone": self.microphone, "speaker": self.speaker });
        let _ = crate::app::write_config(
            CONFIG,
            &serde_json::to_string_pretty(&v).unwrap_or_default(),
        );
    }
}

fn some(id: &str) -> Option<String> {
    (!id.is_empty()).then(|| id.to_string())
}

/// Where the call is, or can be.
pub fn place(app: &App) -> Option<Place> {
    if let Some(a) = &app.collab.calls.active {
        return Some(a.place);
    }
    here(app)
}

/// Where the others are: in the channel one is in, else in the session.
pub fn here(app: &App) -> Option<Place> {
    #[cfg(not(target_arch = "wasm32"))]
    if app.collab.channels.live().is_some_and(|l| l.is_in()) {
        return Some(Place::Channel);
    }
    let session = app.collab.session.as_ref();
    session.filter(|s| s.is_live()).map(|_| Place::Session)
}

/// Joins the call, or leaves it.
pub fn toggle(app: &mut App, ctx: &egui::Context) {
    if let Some(place) = place(app) {
        toggle_at(app, ctx, place);
    }
}

fn toggle_at(app: &mut App, ctx: &egui::Context, place: Place) {
    let was = app.collab.calls.at(place).is_some();
    end(app);
    if !was {
        begin(app, ctx, place);
    }
}

fn begin(app: &mut App, ctx: &egui::Context, place: Place) {
    let Some(line) = place.line(app) else {
        return;
    };
    let c = &mut app.collab.calls;
    c.load();
    c.problem.clear();
    c.quiet.clear();
    let options = nex_voice::Options {
        microphone: some(&c.microphone),
        speaker: some(&c.speaker),
        ..Default::default()
    };
    let (say, wake) = (line.clone(), wake(ctx));
    match Call::start(options, move |piece| say.say(piece), move || wake()) {
        Ok(call) => {
            let incoming = call.incoming();
            line.listen(Some(Box::new(move |who, piece| {
                incoming.packet(who, piece);
            })));
            call.chime(Chime::Joined);
            c.active = Some(Active {
                place,
                call,
                info: CallInfo::default(),
            });
            tell(app);
        }
        Err(e) => c.problem = format!("The call could not start: {e}"),
    }
}

/// Tells the others how one takes part.
fn tell(app: &mut App) {
    let info = |place| app.collab.calls.at(place).map(|a| a.info);
    let session = info(Place::Session);
    #[cfg(not(target_arch = "wasm32"))]
    let channel = info(Place::Channel);
    if let Some(s) = &mut app.collab.session {
        s.set_call(session);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(l) = app.collab.channels.live_mut() {
        if l.call() != channel {
            l.set_call(channel);
        }
    }
}

/// Leaves the call.
pub fn end(app: &mut App) {
    let Some(a) = app.collab.calls.active.take() else {
        return;
    };
    if let Some(line) = a.place.line(app) {
        line.listen(None);
    }
    drop(a);
    tell(app);
}

pub fn mute(app: &mut App) {
    if let Some(a) = &mut app.collab.calls.active {
        a.info.muted = !a.info.muted;
        // who wants to speak wants to hear, too
        if !a.info.muted && a.info.deafened {
            a.info.deafened = false;
            a.call.deafen(false);
        }
        a.call.mute(a.info.muted);
    }
    tell(app);
}

fn deafen(app: &mut App) {
    if let Some(a) = &mut app.collab.calls.active {
        a.info.deafened = !a.info.deafened;
        a.info.muted = a.info.deafened;
        a.call.deafen(a.info.deafened);
        a.call.mute(a.info.muted);
    }
    tell(app);
}

pub fn act(app: &mut App, ctx: &egui::Context, place: Place, action: Action) {
    let c = &mut app.collab.calls;
    match action {
        Action::Toggle => toggle_at(app, ctx, place),
        Action::Mute => mute(app),
        Action::Deafen => deafen(app),
        Action::Quiet(who, on) => {
            if let Some(a) = &c.active {
                a.call.quiet(who, on);
            }
            if on {
                c.quiet.insert(who);
            } else {
                c.quiet.remove(&who);
            }
        }
        Action::Look => {
            let (send, looking) = channel();
            let ctx = ctx.clone();
            c.looking = Some(looking);
            #[cfg(not(target_arch = "wasm32"))]
            std::thread::spawn(move || {
                let _ = send.send((nex_voice::microphones(), nex_voice::speakers()));
                ctx.request_repaint();
            });
            #[cfg(target_arch = "wasm32")]
            nex_voice::look(move |microphones, speakers| {
                let _ = send.send((microphones, speakers));
                ctx.request_repaint();
            });
        }
        Action::Devices(microphone, speaker) => {
            (c.microphone, c.speaker) = (microphone, speaker);
            c.store();
            if let Some(a) = &c.active {
                a.call.devices(some(&c.microphone), some(&c.speaker));
            }
        }
    }
}

/// Somebody joined the call in `place`, or left it.
pub fn called(app: &mut App, ctx: &egui::Context, place: Place, who: PersonId, on: bool) {
    let Some(session) = place.session(app) else {
        return;
    };
    let name = session.people.get(&who).map(|p| p.info.name.clone());
    let talking = session.people.values().filter(|p| p.call.is_some()).count();
    if let Some(a) = app.collab.calls.at(place) {
        if !on {
            a.call.forget(who);
        }
        a.call.chime(if on { Chime::Joined } else { Chime::Left });
    } else if let (true, 1, Some(name)) = (on, talking, name) {
        let place = place.title(app);
        app.notify(
            ctx,
            format!("{name} started a voice call in {place}: File > Collaborate > Join or Leave Voice Call"),
        );
    }
    if !on {
        app.collab.calls.quiet.remove(&who);
    }
}

/// The others in the channel have other numbers now.
#[cfg(not(target_arch = "wasm32"))]
pub fn again(app: &mut App) {
    let c = &mut app.collab.calls;
    if let Some(a) = c.at(Place::Channel) {
        a.call.again();
        c.quiet.clear();
    }
}

pub fn frame(app: &mut App, _: &egui::Context) {
    let place = app.collab.calls.active.as_ref().map(|a| a.place);
    if place.is_some_and(|p| p.is_gone(app)) {
        end(app);
    }
    let c = &mut app.collab.calls;
    if let Some(Ok(found)) = c.looking.as_ref().map(|l| l.try_recv()) {
        c.devices = Some(found);
        c.looking = None;
    }
}

pub fn status_text(app: &App) -> Option<(String, String)> {
    let a = app.collab.calls.active.as_ref()?;
    let text = match a.info {
        CallInfo { deafened: true, .. } => "In a call, sound off",
        CallInfo { muted: true, .. } => "In a call, muted",
        _ => "In a call",
    };
    Some((text.into(), "☎".into()))
}

/// Shows beside a person's name how they take part in the call; a ring
/// lights up while they speak.
pub fn badge(app: &App, ui: &mut egui::Ui, place: Place, who: PersonId, call: Option<CallInfo>) {
    let Some(call) = call else {
        return;
    };
    let c = &app.collab.calls;
    let speaks = c.at(place).is_some_and(|a| {
        let s = a.call.status();
        s.speaking.contains(&who)
    });
    light(ui, speaks);
    ui.weak(match call {
        _ if c.quiet.contains(&who) => "in the call, silenced here",
        CallInfo { deafened: true, .. } => "in the call, sound off",
        CallInfo { muted: true, .. } => "in the call, muted",
        _ if speaks => "speaking",
        _ => "in the call",
    });
}

fn light(ui: &mut egui::Ui, on: bool) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 16.0), egui::Sense::hover());
    let green = if ui.visuals().dark_mode {
        Color32::from_rgb(0xa6, 0xe3, 0xa1)
    } else {
        Color32::from_rgb(0x40, 0xa0, 0x2b)
    };
    if on {
        ui.painter().circle_filled(r.center(), 5.0, green);
    } else {
        ui.painter()
            .circle_stroke(r.center(), 4.0, egui::Stroke::new(1.0, green));
    }
}

/// The buttons of the call in `place`, and what they do.
pub fn bar(app: &App, ui: &mut egui::Ui, place: Place, act: &mut dyn FnMut(Action)) {
    let c = &app.collab.calls;
    let Some(s) = place.session(app) else {
        return;
    };
    let talking = s.people.values().filter(|p| p.call.is_some()).count();
    let active = c.at(place);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Voice call").strong());
        match active {
            None => {
                ui.weak(match talking {
                    0 => "nobody is in it".into(),
                    1 => "1 person is in it".into(),
                    n => format!("{n} people are in it"),
                });
            }
            Some(a) => {
                let status = a.call.status();
                light(ui, status.me);
                ui.weak(match a.info {
                    CallInfo { deafened: true, .. } => "your sound is off",
                    CallInfo { muted: true, .. } => "your microphone is off",
                    _ if status.me => "you are heard",
                    _ => "you are in it",
                });
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let live = s.is_live();
            let title = match (active, talking) {
                (Some(_), _) => "Leave Call",
                (None, 0) => "Start Call",
                _ => "Join Call",
            };
            let b = ui.add_enabled(live || active.is_some(), egui::Button::new(title));
            if b.clicked() {
                act(Action::Toggle);
            }
            if let Some(a) = active {
                let mut on = a.info.deafened;
                let hint = "You hear nobody, and nobody hears you";
                if ui
                    .toggle_value(&mut on, "Sound Off")
                    .on_hover_text(hint)
                    .clicked()
                {
                    act(Action::Deafen);
                }
                let mut on = a.info.muted;
                let hint = "Switches your microphone off";
                if ui
                    .toggle_value(&mut on, "Mute")
                    .on_hover_text(hint)
                    .clicked()
                {
                    act(Action::Mute);
                }
            }
        });
    });
    if let Some(a) = active {
        let status = a.call.status();
        // (the browser does not try again by itself)
        let again = if crate::platform::IS_WEB {
            "."
        } else {
            ". Trying again…"
        };
        for why in [status.microphone, status.speaker].into_iter().flatten() {
            let text = format!("{}{again}", sentence(why));
            ui.add(egui::Label::new(RichText::new(text).color(ui.visuals().error_fg_color)).wrap());
        }
        ui.push_id(("voice", place == Place::Channel), |ui| {
            let r = ui.collapsing("Microphone and loudspeakers", |ui| devices(c, ui, act));
            let unknown = c.devices.is_none() && c.looking.is_none();
            if r.openness > 0.0 && unknown {
                act(Action::Look);
            }
        });
    }
    if !c.problem.is_empty() {
        ui.colored_label(ui.visuals().error_fg_color, &c.problem);
    }
}

/// The text, with a capital letter first.
pub fn sentence(mut text: String) -> String {
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

fn devices(c: &Calls, ui: &mut egui::Ui, act: &mut dyn FnMut(Action)) {
    let none = Default::default();
    let (microphones, speakers) = c.devices.as_ref().unwrap_or(&none);
    let (mut microphone, mut speaker) = (c.microphone.clone(), c.speaker.clone());
    egui::Grid::new("voice_devices")
        .num_columns(2)
        .show(ui, |ui| {
            for (title, all, chosen) in [
                ("Microphone:", microphones, &mut microphone),
                ("Loudspeakers:", speakers, &mut speaker),
            ] {
                let l = ui.label(title);
                let name = match chosen.as_str() {
                    "" => "The system's choice",
                    id => all.iter().find(|d| d.id == id).map_or(id, |d| &d.name),
                };
                crate::narrow::combo(ui.ctx(), egui::ComboBox::from_id_salt(title))
                    .selected_text(name.chars().take(40).collect::<String>())
                    .width(crate::narrow::field(ui.ctx(), 280.0))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(chosen, String::new(), "The system's choice");
                        for d in all {
                            ui.selectable_value(chosen, d.id.clone(), &d.name);
                        }
                    })
                    .response
                    .labelled_by(l.id);
                ui.end_row();
            }
        });
    if microphone != c.microphone || speaker != c.speaker {
        act(Action::Devices(microphone, speaker));
    }
    ui.weak("Your echo and the noise around you are taken out before anything is sent.");
}

/// The menu of somebody in the call: whether they are played here.
#[cfg(not(target_arch = "wasm32"))]
pub fn silence(
    app: &App,
    ui: &mut egui::Ui,
    place: Place,
    who: PersonId,
    act: &mut dyn FnMut(Action),
) {
    let c = &app.collab.calls;
    if c.at(place).is_none() {
        return;
    }
    let mut on = c.quiet.contains(&who);
    let hint = "You do not hear this person; the others still do";
    if ui
        .toggle_value(&mut on, "Silence")
        .on_hover_text(hint)
        .clicked()
    {
        act(Action::Quiet(who, on));
    }
}

/// The dot in somebody's colour.
#[cfg(not(target_arch = "wasm32"))]
pub fn dot(app: &App, ui: &mut egui::Ui, who: PersonId) {
    let dark = app.settings.colors.bg.intensity() < 0.5;
    let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 16.0), egui::Sense::hover());
    ui.painter()
        .circle_filled(r.center(), 5.0, super::colour(who, dark));
}
