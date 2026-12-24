//! The thread of a call: a hundredth of a second at a time, it plays the
//! others and listens to the microphone.

use crate::capture::Capture;
use crate::chime::Chime;
use crate::speaker::Speaker;
use crate::voice::Voice;
use crate::STEP;
use nex_speech::microphone::Microphone;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(10);
/// A microphone or loudspeakers that fail are tried again after this.
const RETRY: Duration = Duration::from_secs(3);
/// The most sound kept from the microphone: what is older is late.
const LATE: usize = 30 * STEP;
/// The most and the least sound that waits for the loudspeakers.
const AHEAD: usize = 8 * STEP;
const BEHIND: usize = 2 * STEP;

/// One of the others.
pub type Who = u16;

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The devices' ids; None is the system's choice.
    pub microphone: Option<String>,
    pub speaker: Option<String>,
    pub muted: bool,
    pub deafened: bool,
}

/// What a call shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    /// Who is heard at the moment.
    pub speaking: BTreeSet<Who>,
    /// One is heard oneself.
    pub me: bool,
    /// Why the microphone or the loudspeakers do not work.
    pub microphone: Option<String>,
    pub speaker: Option<String>,
}

enum Control {
    Packet(Who, Vec<u8>),
    Mute(bool),
    Deafen(bool),
    Quiet(Who, bool),
    Forget(Who),
    Again,
    Devices(Option<String>, Option<String>),
    Chime(Chime),
    /// The call is over ([`Incoming`] may live on in a connection).
    End,
}

/// Takes in the packets of the others, on any thread.
#[derive(Clone)]
pub struct Incoming(Sender<Control>);

impl Incoming {
    pub fn packet(&self, from: Who, packet: Vec<u8>) {
        let _ = self.0.send(Control::Packet(from, packet));
    }
}

/// A call; it ends when this is dropped.
pub struct Call {
    control: Sender<Control>,
    status: Arc<Mutex<Status>>,
}

impl Call {
    /// Starts a call. `send` gets the packets for the others, and `wake`
    /// is called when the [`Status`] changed.
    pub fn start(
        options: Options,
        send: impl Fn(Vec<u8>) + Send + 'static,
        wake: impl Fn() + Send + 'static,
    ) -> std::io::Result<Call> {
        let (control, inbox) = channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let told = status.clone();
        std::thread::Builder::new()
            .name("voice-call".into())
            .spawn(move || {
                Work {
                    inbox,
                    capture: Capture::new(),
                    ear: Device::new(options.microphone),
                    mouth: Device::new(options.speaker),
                    muted: options.muted,
                    deafened: options.deafened,
                    heard: VecDeque::new(),
                    voices: BTreeMap::new(),
                    quiet: BTreeSet::new(),
                    chimes: VecDeque::new(),
                    status: Status::default(),
                    told,
                }
                .run(&send, &wake);
            })?;
        Ok(Call { control, status })
    }

    pub fn incoming(&self) -> Incoming {
        Incoming(self.control.clone())
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn tell(&self, c: Control) {
        let _ = self.control.send(c);
    }

    /// Switches the microphone off, or on again.
    pub fn mute(&self, on: bool) {
        self.tell(Control::Mute(on));
    }

    /// Plays nobody.
    pub fn deafen(&self, on: bool) {
        self.tell(Control::Deafen(on));
    }

    /// Does not play one of them.
    pub fn quiet(&self, who: Who, on: bool) {
        self.tell(Control::Quiet(who, on));
    }

    /// Somebody left the call.
    pub fn forget(&self, who: Who) {
        self.tell(Control::Forget(who));
    }

    /// The others have other numbers from now on.
    pub fn again(&self) {
        self.tell(Control::Again);
    }

    pub fn devices(&self, microphone: Option<String>, speaker: Option<String>) {
        self.tell(Control::Devices(microphone, speaker));
    }

    pub fn chime(&self, chime: Chime) {
        self.tell(Control::Chime(chime));
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        self.tell(Control::End);
    }
}

/// A microphone or loudspeakers, opened again when they fail.
struct Device<T> {
    id: Option<String>,
    open: Option<T>,
    again: Option<Instant>,
    problem: Option<String>,
}

impl<T> Device<T> {
    fn new(id: Option<String>) -> Device<T> {
        Device {
            id,
            open: None,
            again: None,
            problem: None,
        }
    }

    fn close(&mut self) {
        (self.open, self.again, self.problem) = (None, None, None);
    }

    fn failed(&mut self, why: String) {
        self.open = None;
        self.again = Some(Instant::now() + RETRY);
        self.problem = Some(why);
    }

    /// The device, opened if it is not and it is time to try.
    fn get(&mut self, open: impl Fn(Option<&str>) -> Result<T, String>) -> Option<&mut T> {
        if self.open.is_none() && self.again.is_none_or(|t| Instant::now() >= t) {
            match open(self.id.as_deref()) {
                Ok(d) => self.open = Some(d),
                Err(why) => self.failed(why),
            }
        }
        self.open.as_mut()
    }
}

struct Work {
    inbox: Receiver<Control>,
    capture: Capture,
    ear: Device<Microphone>,
    mouth: Device<Speaker>,
    muted: bool,
    deafened: bool,
    heard: VecDeque<f32>,
    voices: BTreeMap<Who, Voice>,
    quiet: BTreeSet<Who>,
    chimes: VecDeque<f32>,
    status: Status,
    told: Arc<Mutex<Status>>,
}

impl Work {
    fn run(mut self, send: &impl Fn(Vec<u8>), wake: &impl Fn()) {
        let mut due = Instant::now();
        while self.controls(send) {
            self.play();
            self.listen(send);
            self.tell(wake);
            due += TICK;
            let now = Instant::now();
            match due.checked_duration_since(now) {
                Some(left) => std::thread::sleep(left),
                // the computer slept, or is very busy: go on from here
                None if now - due > 20 * TICK => due = now,
                None => {}
            }
        }
        // the others hear the end of the word
        if let Some(packet) = self.capture.stop() {
            send(packet);
        }
    }

    /// False when the call is over.
    fn controls(&mut self, send: &impl Fn(Vec<u8>)) -> bool {
        loop {
            match self.inbox.try_recv() {
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) | Ok(Control::End) => return false,
                Ok(Control::Packet(who, packet)) => {
                    if !self.deafened && !self.quiet.contains(&who) {
                        self.voices.entry(who).or_default().arrived(&packet);
                    }
                }
                Ok(Control::Mute(on)) => {
                    self.muted = on;
                    if on {
                        // really off: the system shows that nobody listens
                        self.ear.close();
                        self.heard.clear();
                        if let Some(packet) = self.capture.stop() {
                            send(packet);
                        }
                    }
                }
                Ok(Control::Deafen(on)) => {
                    self.deafened = on;
                    self.voices.clear();
                }
                Ok(Control::Quiet(who, on)) => {
                    if on {
                        self.quiet.insert(who);
                        self.voices.remove(&who);
                    } else {
                        self.quiet.remove(&who);
                    }
                }
                Ok(Control::Forget(who)) => {
                    self.voices.remove(&who);
                    self.quiet.remove(&who);
                }
                Ok(Control::Again) => {
                    self.voices.clear();
                    self.quiet.clear();
                }
                Ok(Control::Devices(microphone, speaker)) => {
                    if self.ear.id != microphone {
                        self.ear = Device::new(microphone);
                        self.heard.clear();
                    }
                    if self.mouth.id != speaker {
                        self.mouth = Device::new(speaker);
                    }
                }
                Ok(Control::Chime(c)) => {
                    if self.chimes.is_empty() {
                        self.chimes.extend(c.sound());
                    }
                }
            }
        }
    }

    fn play(&mut self) {
        let Some(speaker) = self.mouth.get(Speaker::open) else {
            // time passes for the voices all the same
            self.mix();
            return;
        };
        // the clock of the loudspeakers is not this computer's: a step
        // more or less now and then keeps them together
        let steps = match speaker.waiting() {
            n if n > AHEAD => 0,
            n if n < BEHIND && cfg!(any(windows, target_os = "macos")) => 2,
            _ => 1,
        };
        for _ in 0..steps {
            let step = self.mix();
            self.capture.played(&step);
            if let Some(speaker) = self.mouth.open.as_mut() {
                if let Err(why) = speaker.play(&step) {
                    self.mouth.failed(why);
                    return;
                }
                self.mouth.problem = None;
            }
        }
    }

    fn mix(&mut self) -> [f32; STEP] {
        let mut all = [0.0f32; STEP];
        let mut one = [0.0f32; STEP];
        for voice in self.voices.values_mut() {
            voice.play(&mut one);
            all.iter_mut().zip(&one).for_each(|(a, b)| *a += b);
        }
        for s in &mut all {
            *s += self.chimes.pop_front().unwrap_or(0.0);
            // several at once are not clipped, but pressed together
            if s.abs() > 0.7 {
                *s = s.signum() * (0.7 + 0.3 * ((s.abs() - 0.7) / 0.3).tanh());
            }
        }
        all
    }

    fn listen(&mut self, send: &impl Fn(Vec<u8>)) {
        if self.muted {
            return;
        }
        let heard = match self.ear.get(Microphone::open) {
            Some(microphone) => microphone.read(),
            None => return,
        };
        match heard {
            Ok(sound) => {
                if !sound.is_empty() {
                    self.ear.problem = None;
                    self.heard.extend(sound);
                }
            }
            Err(why) => {
                self.ear.failed(why);
                self.heard.clear();
                if let Some(packet) = self.capture.stop() {
                    send(packet);
                }
                return;
            }
        }
        if self.heard.len() > LATE {
            let late = self.heard.len() - LATE / 3;
            self.heard.drain(..late);
        }
        while self.heard.len() >= STEP {
            let step: Vec<f32> = self.heard.drain(..STEP).collect();
            self.capture.heard(&step).into_iter().for_each(send);
        }
    }

    fn tell(&mut self, wake: &impl Fn()) {
        let voices = self.voices.iter();
        let now = Status {
            speaking: voices.filter(|v| v.1.speaking()).map(|v| *v.0).collect(),
            me: self.capture.speaking(),
            microphone: self.ear.problem.clone(),
            speaker: self.mouth.problem.clone(),
        };
        if now != self.status {
            self.status = now.clone();
            if let Ok(mut told) = self.told.lock() {
                *told = now;
            }
            wake();
        }
    }
}
