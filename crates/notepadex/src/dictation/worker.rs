//! The threads of dictation: one hears the microphone and cuts it into
//! utterances, one writes them down, and others write down audio files and
//! download models. They talk to the interface through channels, and wake
//! it when there is something new.

use super::{Punctuation, Settings};
use nex_speech::listen::Listener;
use nex_speech::microphone::Microphone;
use nex_speech::models::{ModelInfo, Stop};
use nex_speech::spoken::{self, Command};
use nex_speech::whisper::{Error, Options, Segment, Whisper};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A model in memory, and its id.
type InMemory = (&'static str, Arc<Whisper>);

/// The model that was used last, kept loaded for the next time.
#[derive(Clone, Default)]
pub struct Loaded(Arc<Mutex<Option<InMemory>>>);

impl Loaded {
    /// The model `info`, from memory or from the folder `models`.
    fn get(
        &self,
        info: &'static ModelInfo,
        models: &std::path::Path,
    ) -> Result<Arc<Whisper>, String> {
        let mut slot = self.0.lock().map_err(|_| "the speech model failed")?;
        if let Some((id, model)) = slot.as_ref() {
            if *id == info.id {
                return Ok(model.clone());
            }
        }
        // the old one goes first: two may not fit in memory
        *slot = None;
        let model = Arc::new(info.load(models)?);
        *slot = Some((info.id, model.clone()));
        Ok(model)
    }

    /// Gives the memory back.
    pub fn unload(&self) {
        // one that is being loaded is wanted
        if let Ok(mut slot) = self.0.try_lock() {
            *slot = None;
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.0.try_lock().map_or(true, |s| s.is_some())
    }
}

/// What dictation tells the editor.
#[derive(Debug, PartialEq)]
pub enum Heard {
    /// Text for the tab with this id.
    Text(u64, String),
    /// "Undo that", said to the tab with this id.
    Undo(u64),
    /// It stops: asked to by voice, or because nothing was said for long.
    Ended(&'static str),
    Failed(String),
}

/// What the threads and the interface share while dictating.
#[derive(Default)]
pub struct Shared {
    /// The microphone is to be closed. What was said is still written.
    stop: AtomicBool,
    /// Nothing more is to be written.
    cancel: AtomicBool,
    /// The tab that is dictated into.
    pub tab: AtomicU64,
    /// How loud it is, as the bits of an f32.
    level: AtomicU32,
    pub speaking: AtomicBool,
    /// The microphone is open.
    pub open: AtomicBool,
    /// The model is loaded.
    pub ready: AtomicBool,
    /// Utterances waiting to be written, or being written.
    pub waiting: AtomicUsize,
}

impl Shared {
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Relaxed))
    }
}

/// Dictation that is going on. Dropping it closes the microphone and
/// forgets what is not written yet.
pub struct Session {
    pub shared: Arc<Shared>,
    pub heard: Receiver<Heard>,
}

impl Session {
    /// Closes the microphone; what was said is still written, and then
    /// `heard` is closed.
    pub fn stop(&self) {
        self.shared.stop.store(true, Relaxed);
    }

    pub fn stopping(&self) -> bool {
        self.shared.stop.load(Relaxed)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        self.shared.cancel.store(true, Relaxed);
    }
}

/// How often the microphone is read.
const TICK: Duration = Duration::from_millis(40);
/// A microphone that gives nothing but zeros this long is switched off or
/// not allowed.
const DEAD: usize = 4 * nex_speech::SAMPLE_RATE as usize;

pub fn dictate(
    ctx: &egui::Context,
    settings: &Settings,
    info: &'static ModelInfo,
    models: PathBuf,
    loaded: Loaded,
    tab: u64,
) -> Session {
    let shared = Arc::new(Shared::default());
    shared.tab.store(tab, Relaxed);
    let (tell, heard) = channel();
    let (said, utterances) = channel::<(u64, Vec<f32>)>();
    {
        let (ctx, shared, tell) = (ctx.clone(), shared.clone(), tell.clone());
        let settings = settings.clone();
        std::thread::spawn(move || {
            if let Err(e) = hear(&ctx, &settings, &shared, &said, &tell) {
                let _ = tell.send(Heard::Failed(e));
            }
            shared.stop.store(true, Relaxed);
            shared.open.store(false, Relaxed);
            shared.speaking.store(false, Relaxed);
            ctx.request_repaint();
        });
    }
    {
        let (ctx, shared) = (ctx.clone(), shared.clone());
        let settings = settings.clone();
        std::thread::spawn(move || {
            let model = match loaded.get(info, &models) {
                Ok(m) => m,
                Err(e) => {
                    let _ = tell.send(Heard::Failed(e));
                    shared.stop.store(true, Relaxed);
                    ctx.request_repaint();
                    return;
                }
            };
            shared.ready.store(true, Relaxed);
            ctx.request_repaint();
            let mut writer = Scribe::new(settings);
            for (tab, sound) in utterances {
                let r = writer.write(&model, tab, &sound, &mut || !shared.cancel.load(Relaxed));
                shared.waiting.fetch_sub(1, Relaxed);
                let stop = matches!(r, Some(Heard::Ended(_) | Heard::Failed(_)));
                if let Some(h) = r {
                    let _ = tell.send(h);
                }
                ctx.request_repaint();
                if stop || shared.cancel.load(Relaxed) {
                    shared.stop.store(true, Relaxed);
                    return;
                }
            }
        });
    }
    Session { shared, heard }
}

/// Listens until told to stop, or until nothing was said for long.
fn hear(
    ctx: &egui::Context,
    settings: &Settings,
    shared: &Shared,
    said: &Sender<(u64, Vec<f32>)>,
    tell: &Sender<Heard>,
) -> Result<(), String> {
    let device = Some(settings.microphone.as_str()).filter(|d| !d.is_empty());
    let microphone = Microphone::open(device)?;
    let mut listener = Listener::new(settings.pause);
    let mut dead = Some(0);
    let say = |sound: Vec<f32>| {
        shared.waiting.fetch_add(1, Relaxed);
        let _ = said.send((shared.tab.load(Relaxed), sound));
    };
    while !shared.stop.load(Relaxed) {
        std::thread::sleep(TICK);
        let sound = microphone.read()?;
        if sound.is_empty() {
            continue;
        }
        shared.open.store(true, Relaxed);
        dead = dead.filter(|_| sound.iter().all(|s| *s == 0.0));
        if let Some(n) = &mut dead {
            *n += sound.len();
            if *n > DEAD {
                return Err(
                    "the microphone is silent: is it switched off, or is NotepadEX \
                            not allowed to use it in the system's privacy settings?"
                        .into(),
                );
            }
        }
        listener.push(&sound).into_iter().for_each(say);
        shared.level.store(listener.level().to_bits(), Relaxed);
        shared.speaking.store(listener.speaking(), Relaxed);
        ctx.request_repaint();
        let enough = settings.stop_after as f32;
        if enough > 0.0 && listener.quiet_for() > enough && shared.waiting.load(Relaxed) == 0 {
            let _ = tell.send(Heard::Ended("Dictation stopped: nothing was said"));
            return Ok(());
        }
    }
    // what was being said
    if let Some(sound) = listener.finish() {
        say(sound);
    }
    Ok(())
}

/// Writes utterances down, each with the ones before it in mind.
struct Scribe {
    settings: Settings,
    /// The end of what was dictated.
    before: String,
}

/// The most of the text before that the model is told.
const BEFORE: usize = 200;

impl Scribe {
    fn new(settings: Settings) -> Scribe {
        Scribe {
            settings,
            before: String::new(),
        }
    }

    fn write(
        &mut self,
        model: &Whisper,
        tab: u64,
        sound: &[f32],
        go_on: &mut dyn FnMut() -> bool,
    ) -> Option<Heard> {
        let options = Options {
            language: self.settings.language(),
            translate: self.settings.translate,
            prompt: format!("{} {}", self.settings.words.trim(), self.before),
        };
        match model.transcribe(sound, &options, &mut |_, _| go_on()) {
            Ok(t) => {
                // translated: the words are English now
                let language = if self.settings.translate {
                    "en"
                } else {
                    &t.language
                };
                self.say(tab, &t.text(), language)
            }
            Err(Error::Cancelled) => None,
            Err(Error::Failed(e)) => Some(Heard::Failed(e)),
        }
    }

    /// What `text`, said in `language`, comes to.
    fn say(&mut self, tab: u64, text: &str, language: &str) -> Option<Heard> {
        if spoken::is_noise(text) {
            return None;
        }
        match spoken::command(text, language) {
            Some(Command::Undo) => return Some(Heard::Undo(tab)),
            Some(Command::Stop) => return Some(Heard::Ended("Dictation stopped")),
            None => {}
        }
        let text = match self.settings.punctuation {
            Punctuation::Both => spoken::punctuate(text, language),
            Punctuation::Automatic => text.to_string(),
            Punctuation::Spoken => spoken::punctuate(&spoken::without_marks(text), language),
        };
        if text.is_empty() {
            return None;
        }
        self.before.push_str(&text);
        self.before.push(' ');
        let extra = self.before.chars().count().saturating_sub(BEFORE);
        if extra > 0 {
            self.before = self.before.chars().skip(extra).collect();
        }
        Some(Heard::Text(tab, text))
    }
}

/// What a file being written down tells the editor.
#[derive(Debug, PartialEq)]
pub enum Filed {
    /// How much is done, and what was said since.
    Progress(f32, Vec<Segment>),
    /// The language it turned out to be, when it is over.
    Done(String),
    Failed(String),
}

/// An audio file being written down. Dropping it cancels.
pub struct FileJob {
    pub news: Receiver<Filed>,
    _until: Cancel,
}

/// Tells a thread to stop when dropped.
struct Cancel(Arc<AtomicBool>);

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

pub fn transcribe(
    ctx: &egui::Context,
    path: PathBuf,
    options: Options,
    info: &'static ModelInfo,
    models: PathBuf,
    loaded: Loaded,
) -> FileJob {
    let (send, news) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let until = Cancel(cancel.clone());
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let tell = |n: Filed| {
            let _ = send.send(n);
            ctx.request_repaint();
        };
        let mut go_on = || !cancel.load(Relaxed);
        let mut run = || -> Result<String, Error> {
            let sound = nex_speech::audio::read(&path, &mut go_on)?;
            let model = loaded.get(info, &models).map_err(Error::Failed)?;
            let done = model.transcribe(&sound, &options, &mut |done, segments| {
                if !segments.is_empty() {
                    tell(Filed::Progress(done, segments.to_vec()));
                }
                !cancel.load(Relaxed)
            })?;
            Ok(done.language)
        };
        match run() {
            Ok(language) => tell(Filed::Done(language)),
            Err(Error::Cancelled) => {}
            Err(Error::Failed(e)) => tell(Filed::Failed(e)),
        }
    });
    FileJob {
        news,
        _until: until,
    }
}

/// A model being downloaded. Dropping it cancels; what there is so far is
/// kept for the next time.
pub struct Download {
    pub model: &'static ModelInfo,
    /// The bytes there are.
    pub have: Arc<AtomicU64>,
    pub result: Receiver<Result<(), String>>,
    _until: Cancel,
}

pub fn download(ctx: &egui::Context, model: &'static ModelInfo, models: PathBuf) -> Download {
    let (send, result) = channel();
    let have = Arc::new(AtomicU64::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    let until = Cancel(cancel.clone());
    let (ctx, count) = (ctx.clone(), have.clone());
    std::thread::spawn(move || {
        let mut drawn = Instant::now();
        let r = model.download(&models, &mut |n| {
            count.store(n, Relaxed);
            if drawn.elapsed() > Duration::from_millis(100) {
                drawn = Instant::now();
                ctx.request_repaint();
            }
            !cancel.load(Relaxed)
        });
        match r {
            Ok(()) => {
                let _ = send.send(Ok(()));
            }
            Err(Stop::Failed(e)) => {
                let _ = send.send(Err(e));
            }
            Err(Stop::Cancelled) => {}
        }
        ctx.request_repaint();
    });
    Download {
        model,
        have,
        result,
        _until: until,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scribe(punctuation: Punctuation) -> Scribe {
        Scribe::new(Settings {
            punctuation,
            ..Default::default()
        })
    }

    #[test]
    fn what_is_said_is_written() {
        let mut s = scribe(Punctuation::Both);
        let text = |t: &str| Some(Heard::Text(7, t.into()));
        assert_eq!(s.say(7, "Hello comma world.", "en"), text("Hello, world."));
        assert_eq!(s.say(7, "[BLANK_AUDIO]", "en"), None);
        assert_eq!(s.say(7, "Undo that.", "en"), Some(Heard::Undo(7)));
        assert!(matches!(
            s.say(7, "Stop dictation.", "en"),
            Some(Heard::Ended(_))
        ));
        // commands and noise are not part of the text
        assert_eq!(s.before, "Hello, world. ");
    }

    #[test]
    fn signs_as_chosen() {
        let mut s = scribe(Punctuation::Automatic);
        let r = s.say(1, "Hello comma world.", "en");
        assert_eq!(r, Some(Heard::Text(1, "Hello comma world.".into())));
        let mut s = scribe(Punctuation::Spoken);
        let r = s.say(1, "Hello, world. How are you, question mark?", "en");
        assert_eq!(r, Some(Heard::Text(1, "Hello world how are you?".into())));
    }

    #[test]
    fn the_text_before_stays_short() {
        let mut s = scribe(Punctuation::Both);
        for _ in 0..50 {
            s.say(1, "Žltý kôň skáče.", "sk");
        }
        assert_eq!(s.before.chars().count(), BEFORE);
        assert!(s.before.ends_with("skáče. "));
    }
}
