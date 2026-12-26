//! A call in the web app. The page has one thread: the browser plays and
//! listens on another one (an AudioWorklet, website/static/app/call.js) and
//! asks for the next steps from there. That goes on while the page is in
//! the background, when it draws nothing.

use crate::capture::Capture;
use crate::mixer::Mixer;
use crate::resample::Resampler;
use crate::{Chime, Options, Status, Who, RATE, STEP};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use wasm_bindgen::prelude::*;

/// The most sound kept from the microphone: what is older is late.
const LATE: usize = 30 * STEP;
/// The sound that waits to be played, in samples: at least so much, and at
/// most when the page is busy now and then.
const AHEAD: usize = 6 * STEP;
const FAR_AHEAD: usize = 25 * STEP;
/// After so many steps without a gap, less waits again.
const STEADY: u32 = 1000;

#[wasm_bindgen(module = "/src/web.js")]
extern "C" {
    #[wasm_bindgen(js_name = callOpen)]
    fn call_open(speaker: Option<String>, tick: &JsValue, trouble: &JsValue) -> JsValue;
    #[wasm_bindgen(js_name = callListen)]
    fn call_listen(call: &JsValue, on: bool, device: Option<String>);
    #[wasm_bindgen(js_name = callSpeaker)]
    fn call_speaker(call: &JsValue, device: Option<String>);
    #[wasm_bindgen(js_name = callPlay)]
    fn call_play(call: &JsValue, sound: &[f32]);
    #[wasm_bindgen(js_name = callClose)]
    fn call_close(call: &JsValue);
    #[wasm_bindgen(js_name = callDevices)]
    fn call_devices(deliver: &JsValue);
}

/// One to choose from: what to open it by, and its name for people.
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

/// Finds the microphones and the loudspeakers. (The browser tells their
/// names once it was allowed to use one.)
pub fn look(deliver: impl FnOnce(Vec<Device>, Vec<Device>) + 'static) {
    let deliver = Closure::once_into_js(move |all: js_sys::Array| {
        let (mut microphones, mut speakers) = (Vec::new(), Vec::new());
        let texts: Vec<String> = all.iter().filter_map(|t| t.as_string()).collect();
        for [kind, id, name] in texts.as_chunks::<3>().0 {
            let to = match kind.as_str() {
                "audioinput" => &mut microphones,
                _ => &mut speakers,
            };
            to.push(Device {
                id: id.clone(),
                name: name.clone(),
            });
        }
        deliver(microphones, speakers);
    });
    call_devices(&deliver);
}

struct Work {
    capture: Capture,
    mixer: Mixer,
    muted: bool,
    microphone: Option<String>,
    /// The rate of the browser's sound, and to and from it.
    rate: u32,
    from: Resampler,
    to: Resampler,
    heard: VecDeque<f32>,
    /// How much waits to be played.
    ahead: usize,
    steady: u32,
    status: Status,
    /// Why the microphone or the loudspeakers do not work.
    trouble: [Option<String>; 2],
    send: Box<dyn Fn(Vec<u8>)>,
    wake: Box<dyn Fn()>,
}

impl Work {
    fn tell(&mut self) {
        let now = Status {
            speaking: self.mixer.speaking(),
            me: self.capture.speaking(),
            microphone: self.trouble[0].clone(),
            speaker: self.trouble[1].clone(),
        };
        if now != self.status {
            self.status = now;
            (self.wake)();
        }
    }

    fn stop(&mut self) {
        self.heard.clear();
        if let Some(packet) = self.capture.stop() {
            (self.send)(packet);
        }
    }

    /// The browser heard this much, has `waiting` samples left to play, and
    /// ran out of them since the last time when `gap` says so. Returns what
    /// it plays next.
    fn tick(&mut self, rate: u32, sound: &[f32], waiting: usize, gap: bool) -> Vec<f32> {
        if rate != self.rate {
            self.rate = rate;
            self.from = Resampler::between(rate, RATE);
            self.to = Resampler::between(RATE, rate);
        }
        if !self.muted && !sound.is_empty() {
            let mut mono = Vec::new();
            self.from.push(sound, &mut mono);
            self.heard.extend(mono);
            if self.heard.len() > LATE {
                let late = self.heard.len() - LATE / 3;
                self.heard.drain(..late);
            }
            while self.heard.len() >= STEP {
                let step: Vec<f32> = self.heard.drain(..STEP).collect();
                self.capture
                    .heard(&step)
                    .into_iter()
                    .for_each(|p| (self.send)(p));
            }
        }
        self.steady += 1;
        if gap {
            self.ahead = (self.ahead + 2 * STEP).min(FAR_AHEAD);
            self.steady = 0;
        } else if self.steady > STEADY {
            self.ahead = (self.ahead - STEP).max(AHEAD);
            self.steady = 0;
        }
        let there = waiting as u64 * u64::from(RATE) / u64::from(rate.max(1));
        let missing = self.ahead.saturating_sub(there as usize);
        let mut out = Vec::new();
        for _ in 0..missing.div_ceil(STEP) {
            self.to.push(&self.mixer.play(), &mut out);
        }
        self.tell();
        out
    }
}

/// Takes in the packets of the others.
#[derive(Clone)]
pub struct Incoming(Weak<RefCell<Work>>);

impl Incoming {
    pub fn packet(&self, from: Who, packet: Vec<u8>) {
        if let Some(work) = self.0.upgrade() {
            work.borrow_mut().mixer.arrived(from, &packet);
        }
    }
}

/// A call; it ends when this is dropped.
pub struct Call {
    work: Rc<RefCell<Work>>,
    page: Rc<JsValue>,
    _tick: Closure<dyn FnMut(f64, js_sys::Float32Array, f64, bool)>,
    _trouble: Closure<dyn FnMut(bool, Option<String>)>,
}

impl Call {
    /// Starts a call. `send` gets the packets for the others, and `wake`
    /// is called when the [`Status`] changed.
    pub fn start(
        options: Options,
        send: impl Fn(Vec<u8>) + 'static,
        wake: impl Fn() + 'static,
    ) -> std::io::Result<Call> {
        let work = Rc::new(RefCell::new(Work {
            capture: Capture::new(),
            mixer: Mixer::new(options.deafened),
            muted: options.muted,
            microphone: options.microphone.clone(),
            rate: RATE,
            from: Resampler::between(RATE, RATE),
            to: Resampler::between(RATE, RATE),
            heard: VecDeque::new(),
            ahead: AHEAD,
            steady: 0,
            status: Status::default(),
            trouble: [None, None],
            send: Box::new(send),
            wake: Box::new(wake),
        }));
        let page: Rc<RefCell<JsValue>> = Rc::default();
        let (theirs, sounds) = (Rc::downgrade(&work), page.clone());
        let tick = Closure::<dyn FnMut(f64, js_sys::Float32Array, f64, bool)>::new(
            move |rate: f64, sound: js_sys::Float32Array, waiting: f64, gap: bool| {
                let Some(work) = theirs.upgrade() else {
                    return;
                };
                let out =
                    work.borrow_mut()
                        .tick(rate as u32, &sound.to_vec(), waiting as usize, gap);
                if !out.is_empty() {
                    call_play(&sounds.borrow(), &out);
                }
            },
        );
        let theirs = Rc::downgrade(&work);
        let trouble = Closure::<dyn FnMut(bool, Option<String>)>::new(
            move |speaker: bool, why: Option<String>| {
                if let Some(work) = theirs.upgrade() {
                    let mut work = work.borrow_mut();
                    if !speaker && why.is_some() {
                        work.stop();
                    }
                    work.trouble[usize::from(speaker)] = why;
                    work.tell();
                }
            },
        );
        let open = call_open(options.speaker, tick.as_ref(), trouble.as_ref());
        *page.borrow_mut() = open.clone();
        call_listen(&open, !options.muted, options.microphone);
        Ok(Call {
            work,
            page: Rc::new(open),
            _tick: tick,
            _trouble: trouble,
        })
    }

    pub fn incoming(&self) -> Incoming {
        Incoming(Rc::downgrade(&self.work))
    }

    pub fn status(&self) -> Status {
        self.work.borrow().status.clone()
    }

    /// Switches the microphone off, or on again.
    pub fn mute(&self, on: bool) {
        let mut work = self.work.borrow_mut();
        work.muted = on;
        if on {
            work.stop();
            work.trouble[0] = None;
        }
        // really off: the browser shows that nobody listens
        call_listen(&self.page, !on, work.microphone.clone());
        work.tell();
    }

    /// Plays nobody.
    pub fn deafen(&self, on: bool) {
        self.work.borrow_mut().mixer.deafen(on);
    }

    /// Does not play one of them.
    pub fn quiet(&self, who: Who, on: bool) {
        self.work.borrow_mut().mixer.quiet(who, on);
    }

    /// Somebody left the call.
    pub fn forget(&self, who: Who) {
        self.work.borrow_mut().mixer.forget(who);
    }

    /// The others have other numbers from now on.
    pub fn again(&self) {
        self.work.borrow_mut().mixer.again();
    }

    pub fn devices(&self, microphone: Option<String>, speaker: Option<String>) {
        let mut work = self.work.borrow_mut();
        if work.microphone != microphone {
            work.microphone = microphone.clone();
            call_listen(&self.page, !work.muted, microphone);
        }
        call_speaker(&self.page, speaker);
    }

    pub fn chime(&self, chime: Chime) {
        self.work.borrow_mut().mixer.chime(chime);
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        call_close(&self.page);
        // the others hear the end of the word
        self.work.borrow_mut().stop();
    }
}
