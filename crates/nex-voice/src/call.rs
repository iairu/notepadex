//! The thread of a call: a hundredth of a second at a time, it plays the
//! others and listens to the microphone.

use crate::capture::Capture;
use crate::chime::Chime;
use crate::mixer::Mixer;
use crate::speaker::Speaker;
use crate::{Options, Status, Who, STEP};
use nex_speech::microphone::Microphone;
use std::collections::VecDeque;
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
                    mixer: Mixer::new(options.deafened),
                    heard: VecDeque::new(),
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
    mixer: Mixer,
    heard: VecDeque<f32>,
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
                Ok(Control::Packet(who, packet)) => self.mixer.arrived(who, &packet),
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
                Ok(Control::Deafen(on)) => self.mixer.deafen(on),
                Ok(Control::Quiet(who, on)) => self.mixer.quiet(who, on),
                Ok(Control::Forget(who)) => self.mixer.forget(who),
                Ok(Control::Again) => self.mixer.again(),
                Ok(Control::Devices(microphone, speaker)) => {
                    if self.ear.id != microphone {
                        self.ear = Device::new(microphone);
                        self.heard.clear();
                    }
                    if self.mouth.id != speaker {
                        self.mouth = Device::new(speaker);
                    }
                }
                Ok(Control::Chime(c)) => self.mixer.chime(c),
            }
        }
    }

    fn play(&mut self) {
        let Some(speaker) = self.mouth.get(Speaker::open) else {
            // time passes for the voices all the same
            self.mixer.play();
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
            let step = self.mixer.play();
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
        let now = Status {
            speaking: self.mixer.speaking(),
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
