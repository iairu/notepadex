//! Edit > Dictation: speech turned into text at the caret, and audio files
//! turned into documents, by a Whisper model that runs on this computer
//! (the nex-speech crate). Nothing that is said leaves it. The model is
//! only downloaded when the user picks one in the settings window.
//!
//! While dictation is on, a bar at the bottom of the window shows how loud
//! it is and what is going on. Each utterance (speech between two pauses)
//! is written where the caret is, as one undo step. "Comma" writes a
//! comma, "new line" starts a line, "undo that" takes the last utterance
//! back and "stop dictation" ends it, in 19 languages.
//!
//! The settings are kept in `dictation.json` in the settings folder, the
//! models in the `speech` folder of this computer's settings folder (never
//! in one that is kept in the cloud: they are large). Desktop only.

mod ui;
mod worker;

use crate::app::App;
use crate::scroll_menu::UiExt as _;
use nex_core::Document;
use nex_speech::microphone::Device;
use nex_speech::models::{self, ModelInfo};
use nex_speech::whisper::Options;
use nex_speech::write::{Format, Writer};
use nex_speech::{languages, spoken};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, TryRecvError};
pub use ui::meter;
use worker::Heard;
pub use worker::{FileJob, Filed};

pub const CMD_DICTATE: i32 = 953_100;
pub const CMD_TRANSCRIBE: i32 = 953_101;
pub const CMD_SETTINGS: i32 = 953_102;

pub const MENU_TITLE: &str = "Dictation";

/// Edit > Dictation: title, id.
pub const MENU: [(&str, i32); 3] = [
    ("Dictate at the Caret", CMD_DICTATE),
    ("Transcribe Audio File...", CMD_TRANSCRIBE),
    ("Dictation Settings...", CMD_SETTINGS),
];

const FILE: &str = "dictation.json";
/// The model leaves the memory after this long without use, in seconds.
const UNLOAD_AFTER: f64 = 300.0;

/// Where the signs of dictated text come from.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Punctuation {
    /// The model writes them, and those that are said are added.
    #[default]
    Both,
    /// Only the model.
    Automatic,
    /// Only those that are said.
    Spoken,
}

impl Punctuation {
    const ALL: [Punctuation; 3] = [Self::Both, Self::Automatic, Self::Spoken];

    fn id(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Automatic => "automatic",
            Self::Spoken => "spoken",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Both => "Automatic, and what I say",
            Self::Automatic => "Automatic only",
            Self::Spoken => "Only what I say",
        }
    }
}

/// The settings (dictation.json).
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// The id of the model; empty: none was chosen yet.
    pub model: String,
    /// The code of the language spoken; empty: found out.
    pub language: String,
    /// The id of the microphone; empty: the system's.
    pub microphone: String,
    pub punctuation: Punctuation,
    /// Write English, whatever is spoken.
    pub translate: bool,
    /// Names and words that come up, for the model to know.
    pub words: String,
    /// The silence that ends an utterance, in seconds.
    pub pause: f32,
    /// Dictation stops after this many seconds of silence; 0: never.
    pub stop_after: u32,
    /// What audio files become.
    pub format: Format,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            model: String::new(),
            language: String::new(),
            microphone: String::new(),
            punctuation: Punctuation::Both,
            translate: false,
            words: String::new(),
            pause: 0.8,
            stop_after: 60,
            format: Format::Text,
        }
    }
}

impl Settings {
    fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        Settings {
            model: s("model"),
            language: s("language"),
            microphone: s("microphone"),
            punctuation: Punctuation::ALL
                .into_iter()
                .find(|p| v["punctuation"] == p.id())
                .unwrap_or_default(),
            translate: v["translateToEnglish"].as_bool().unwrap_or(d.translate),
            words: s("words"),
            pause: v["pauseSeconds"]
                .as_f64()
                .map_or(d.pause, |p| (p as f32).clamp(0.3, 3.0)),
            stop_after: v["stopAfterSeconds"]
                .as_u64()
                .map_or(d.stop_after, |n| n.min(3600) as u32),
            format: v["fileFormat"]
                .as_str()
                .and_then(Format::from_id)
                .unwrap_or_default(),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "model": self.model,
            "language": self.language,
            "microphone": self.microphone,
            "punctuation": self.punctuation.id(),
            "translateToEnglish": self.translate,
            "words": self.words,
            // two digits: 0.8, not 0.800000011920929
            "pauseSeconds": (self.pause as f64 * 100.0).round() / 100.0,
            "stopAfterSeconds": self.stop_after,
            "fileFormat": self.format.id(),
        })
    }

    /// The language to tell the model, unless it finds out.
    fn language(&self) -> Option<String> {
        Some(self.language.clone()).filter(|l| !l.is_empty())
    }

    fn language_name(&self) -> &str {
        match self.language.as_str() {
            "" => "Any language",
            code => languages::name(code),
        }
    }
}

/// Text that was dictated: where, and what the document was like after.
struct Written {
    tab: u64,
    revision: u64,
    caret: usize,
}

/// An audio file being written into a document.
struct Transcribing {
    job: worker::FileJob,
    name: String,
    tab: u64,
    writer: Writer,
    done: f32,
}

/// The Transcribe Audio File window.
struct Transcribe {
    path: PathBuf,
}

#[derive(Default)]
pub struct Dictation {
    settings: Settings,
    read: bool,
    loaded: worker::Loaded,
    session: Option<worker::Session>,
    file: Option<Transcribing>,
    download: Option<worker::Download>,
    /// What went wrong, for the settings window.
    error: Option<String>,
    /// The settings window is open.
    window: bool,
    transcribe: Option<Transcribe>,
    /// The microphones, once they are known.
    devices: Option<Vec<Device>>,
    looking: Option<Receiver<Vec<Device>>>,
    /// What was dictated, for "undo that"; the last one at the end.
    written: Vec<Written>,
    /// When the model was last needed.
    used: f64,
}

#[cfg(test)]
pub fn default_text() -> String {
    Settings::default().to_json().to_string()
}

/// The folder the models are downloaded into.
fn models_dir() -> PathBuf {
    match std::env::var_os("NOTEPADEX_SPEECH_MODELS") {
        Some(dir) => dir.into(),
        None => crate::app::local_config_dir().join("speech"),
    }
}

impl Dictation {
    /// `settings.json` changed them: read again when they are needed.
    pub fn reload_settings(&mut self) {
        self.read = false;
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn choose(&mut self, model: &str) {
        self.load();
        self.settings.model = model.to_string();
    }

    fn load(&mut self) {
        if std::mem::replace(&mut self.read, true) {
            return;
        }
        if let Some(v) =
            crate::settings_json::stores::read(FILE).and_then(|t| serde_json::from_str(&t).ok())
        {
            self.settings = Settings::from_json(&v);
        }
    }

    fn save(&self) {
        let text = serde_json::to_string_pretty(&self.settings.to_json()).unwrap_or_default();
        let _ = crate::settings_json::stores::write(FILE, &(text + "\n"));
    }

    /// The model chosen, when it is there.
    fn model(&self) -> Option<&'static ModelInfo> {
        models::find(&self.settings.model).filter(|m| m.ready(&models_dir()))
    }

    /// Whether the microphone is on, or something said is still written.
    pub fn on(&self) -> bool {
        self.session.is_some()
    }

    /// Whether a speech model is there to write with.
    pub fn ready(&self) -> bool {
        self.model().is_some()
    }

    /// The microphone that was chosen; empty: the system's.
    pub fn microphone(&self) -> String {
        self.settings.microphone.clone()
    }

    /// Ends dictation; what was said is still written.
    pub fn stop(&self) {
        if let Some(s) = &self.session {
            s.stop();
        }
    }

    /// Whether the bar at the bottom of the window shows.
    pub fn shows_bar(&self) -> bool {
        self.session.is_some() || self.file.is_some()
    }

    fn start_download(&mut self, ctx: &egui::Context, model: &'static ModelInfo) {
        self.error = None;
        self.download = Some(worker::download(ctx, model, models_dir()));
    }

    /// Asks the system for its microphones, on a thread.
    fn look_for_devices(&mut self, ctx: &egui::Context) {
        let (send, looking) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(nex_speech::microphone::devices());
            ctx.request_repaint();
        });
        self.looking = Some(looking);
    }
}

pub fn handles(id: i32) -> bool {
    (CMD_DICTATE..=CMD_SETTINGS).contains(&id)
}

pub fn checked(app: &App, id: i32) -> bool {
    id == CMD_DICTATE && app.dictation.on()
}

pub fn default_key(id: i32) -> Option<egui::KeyboardShortcut> {
    use egui::{Key, KeyboardShortcut, Modifiers};
    (id == CMD_DICTATE).then(|| KeyboardShortcut::new(Modifiers::CTRL, Key::F9))
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .map(|(t, id)| (format!("Dictation: {}", t.trim_end_matches("...")), *id))
}

/// Edit > Dictation.
pub fn edit_menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    ui.scroll_menu_button(MENU_TITLE, |ui| {
        for (title, id) in MENU {
            let text = if checked(app, id) {
                format!("✔ {title}")
            } else {
                title.to_string()
            };
            let mut button = egui::Button::new(text);
            if let Some(s) = app.shortcut_text.get(&id) {
                button = button.shortcut_text(s.as_str());
            }
            if ui.add(button).clicked() {
                *clicked = Some(id);
            }
        }
    });
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    app.dictation.load();
    match id {
        CMD_DICTATE => toggle(app, ctx),
        CMD_TRANSCRIBE => pick_file(app, ctx),
        CMD_SETTINGS => open_settings(app, ctx),
        _ => {}
    }
}

fn open_settings(app: &mut App, ctx: &egui::Context) {
    app.dictation.window = true;
    app.dictation.look_for_devices(ctx);
}

/// Opens the settings, where a speech model is chosen.
pub fn ask_for_model(app: &mut App, ctx: &egui::Context) {
    app.dictation.load();
    open_settings(app, ctx);
}

/// Writes down the recording at `path`, for a note (crate::note_audio).
pub fn write_down(app: &mut App, ctx: &egui::Context, path: PathBuf) -> Option<FileJob> {
    let model = app.dictation.model()?;
    let d = &app.dictation;
    let options = Options {
        language: d.settings.language(),
        translate: d.settings.translate && model.translates,
        prompt: d.settings.words.clone(),
    };
    let loaded = d.loaded.clone();
    Some(worker::transcribe(
        ctx,
        path,
        options,
        model,
        models_dir(),
        loaded,
    ))
}

/// The tab whose text is edited, unless it cannot be written into.
fn writable(app: &App) -> Option<usize> {
    if app.tabs.is_empty() {
        return None;
    }
    let i = app.active.min(app.tabs.len() - 1);
    let di = crate::views::document_index(app, i);
    let other = crate::huge_view::active(app)
        || crate::hex_view::active(app)
        || crate::pdf_view::active(app)
        || crate::canvas::active(app)
        || crate::umlet::active(app)
        || crate::diagram::active(app)
        || crate::kanban::active(app)
        || crate::csv_view::active(app)
        || crate::image_view::shows(app, di);
    (!other && !app.tabs[i].view.read_only && !app.tabs[di].view.read_only).then_some(di)
}

fn toggle(app: &mut App, ctx: &egui::Context) {
    if let Some(s) = &app.dictation.session {
        if s.stopping() {
            // asked twice: do not wait for the rest
            app.dictation.session = None;
        } else {
            s.stop();
        }
        return;
    }
    let Some(model) = app.dictation.model() else {
        open_settings(app, ctx);
        app.notify(ctx, "Choose a speech model to dictate with");
        return;
    };
    let Some(index) = writable(app) else {
        app.notify(ctx, "This document cannot be dictated into");
        return;
    };
    let tab = app.tabs[index].id;
    let d = &mut app.dictation;
    d.written.clear();
    d.session = Some(worker::dictate(
        ctx,
        &d.settings,
        model,
        models_dir(),
        d.loaded.clone(),
        tab,
    ));
    let active = app.active.min(app.tabs.len() - 1);
    app.tabs[active].view.focus = true;
}

fn pick_file(app: &mut App, ctx: &egui::Context) {
    if app.dictation.file.is_some() {
        app.notify(ctx, "Another audio file is still being transcribed");
        return;
    }
    // NOTEPADEX_TRANSCRIBE: a development hook, the file without asking
    let path = std::env::var_os("NOTEPADEX_TRANSCRIBE").map(PathBuf::from);
    let path = path.or_else(|| {
        rfd::FileDialog::new()
            .set_title("Transcribe Audio File")
            .add_filter("Audio and video", nex_speech::audio::EXTENSIONS)
            .add_filter("All files", &["*"])
            .pick_file()
    });
    if let Some(path) = path {
        app.dictation.transcribe = Some(Transcribe { path });
    }
}

/// Writes down the file of the Transcribe window, into a new document.
fn transcribe(app: &mut App, ctx: &egui::Context) {
    let Some(model) = app.dictation.model() else {
        open_settings(app, ctx);
        return;
    };
    let Some(Transcribe { path }) = app.dictation.transcribe.take() else {
        return;
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = name.into_owned();
    let settings = app.dictation.settings.clone();
    let writer = Writer::new(settings.format);
    app.new_document();
    let i = app.tabs.len() - 1;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    app.tabs[i].untitled = format!("{stem}.{}", settings.format.extension());
    append(&mut app.tabs[i].doc, writer.start());
    app.activate(i);
    let tab = app.tabs[i].id;
    let options = Options {
        language: settings.language(),
        translate: settings.translate && model.translates,
        prompt: settings.words,
    };
    let d = &mut app.dictation;
    d.file = Some(Transcribing {
        job: worker::transcribe(ctx, path, options, model, models_dir(), d.loaded.clone()),
        name,
        tab,
        writer,
        done: 0.0,
    });
}

/// `text` with the line ends of `doc`.
fn with_eol(text: &str, doc: &Document) -> String {
    match doc.eol.as_str() {
        "\n" => text.to_string(),
        eol => text.replace('\n', eol),
    }
}

/// Adds `text` at the end of `doc`; the caret stays, unless it was there.
fn append(doc: &mut Document, text: &str) {
    if text.is_empty() {
        return;
    }
    let end = doc.len_chars();
    let sel = doc.sel;
    let text = with_eol(text, doc);
    doc.replace_range(end, end, &text);
    if sel.caret != end {
        doc.sel = sel;
    } else {
        doc.set_caret(doc.len_chars(), false);
    }
}

/// Writes `text`, which was said, over the selection or at the caret of
/// `doc`. `follows`: the caret is where the last dictated text ended.
fn insert(doc: &mut Document, text: &str, follows: bool) {
    let start = doc.sel.start();
    let line = doc.line_start(doc.line_of(start));
    let before = doc.slice(line.max(start.saturating_sub(40)), start);
    let (over, text) = spoken::join(&before, text, follows && doc.sel.is_empty());
    if over > 0 {
        doc.sel.anchor = start - over;
        doc.sel.caret = start;
    }
    let text = with_eol(&text, doc);
    doc.insert(&text);
}

/// Lets go of the speech model, unless it is in use.
pub fn free(app: &mut App) {
    let writing = app.note_audio.transcribing();
    let d = &mut app.dictation;
    if d.session.is_none() && d.file.is_none() && !writing {
        d.loaded.unload();
    }
}

/// Every frame: what was heard goes into the documents, downloads and
/// files go on, and the windows are drawn.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    app.dictation.load();
    let now = ctx.input(|i| i.time);
    listen(app, ctx);
    file(app, ctx);
    download(app, ctx);
    let writing = app.note_audio.transcribing();
    let d = &mut app.dictation;
    if let Some(list) = d.looking.as_ref().and_then(|l| l.try_recv().ok()) {
        d.devices = Some(list);
        d.looking = None;
    }
    if d.session.is_some() || d.file.is_some() || writing {
        d.used = now;
    } else if d.used > 0.0 {
        // the model takes up to 2 GB of memory
        let left = d.used + UNLOAD_AFTER - now;
        if left <= 0.0 {
            d.loaded.unload();
            d.used = if d.loaded.is_loaded() { now } else { 0.0 };
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left + 0.1));
        }
    }
    ui::bar(app, ctx);
    ui::settings(app, ctx);
    ui::transcribe(app, ctx);
}

fn listen(app: &mut App, ctx: &egui::Context) {
    let Some(session) = &app.dictation.session else {
        return;
    };
    // what is said from now on goes into the tab that is looked at
    if let Some(i) = writable(app) {
        session.shared.tab.store(app.tabs[i].id, Relaxed);
    }
    let mut news = Vec::new();
    let over = loop {
        match session.heard.try_recv() {
            Ok(h) => news.push(h),
            Err(TryRecvError::Empty) => break false,
            Err(TryRecvError::Disconnected) => break true,
        }
    };
    if over {
        app.dictation.session = None;
    }
    for h in news {
        match h {
            Heard::Text(tab, text) => write(app, ctx, tab, &text),
            Heard::Undo(tab) => take_back(app, ctx, tab),
            Heard::Ended(why) => app.notify(ctx, why),
            Heard::Failed(e) => {
                // threads that wait for each other end with it
                app.dictation.session = None;
                app.notify(ctx, crate::said!("Dictation: {e}"));
                app.dictation.error = Some(e);
                open_settings(app, ctx);
            }
        }
    }
}

fn write(app: &mut App, ctx: &egui::Context, tab: u64, text: &str) {
    let Some(i) = app.tabs.iter().position(|t| t.id == tab) else {
        return;
    };
    if app.tabs[i].view.read_only {
        app.notify(ctx, "This document cannot be dictated into");
        return;
    }
    let doc = &mut app.tabs[i].doc;
    let last = app.dictation.written.last();
    let follows = last
        .is_some_and(|w| w.tab == tab && w.revision == doc.revision() && w.caret == doc.sel.caret);
    insert(doc, text, follows);
    app.dictation.written.push(Written {
        tab,
        revision: doc.revision(),
        caret: doc.sel.caret,
    });
    reveal(app, tab);
    // a screen reader says what was written
    crate::a11y::announce(ctx, text.to_string());
}

/// Shows the caret of the document `tab` in every view of it.
fn reveal(app: &mut App, tab: u64) {
    for i in 0..app.tabs.len() {
        let di = crate::views::document_index(app, i);
        if app.tabs[di].id == tab {
            let doc = &app.tabs[di].doc;
            let caret = doc.sel.caret;
            let column = caret - doc.line_start(doc.line_of(caret));
            let view = &mut app.tabs[i].view;
            // a whole sentence may reach past the widest line drawn so far:
            // the view has to know before it can scroll there
            view.max_cols = view.max_cols.max(column);
            view.reveal_caret = true;
        }
    }
}

/// "Undo that": the last utterance goes, unless something else was changed
/// since.
fn take_back(app: &mut App, ctx: &egui::Context, tab: u64) {
    let index = app.tabs.iter().position(|t| t.id == tab);
    let written = &mut app.dictation.written;
    let last = match (index, written.last()) {
        (Some(i), Some(w)) if w.tab == tab && w.revision == app.tabs[i].doc.revision() => i,
        _ => {
            app.notify(
                ctx,
                crate::shortcuts::shown("The text was changed since: undo it with Ctrl+Z"),
            );
            return;
        }
    };
    let doc = &mut app.tabs[last].doc;
    doc.undo();
    written.pop();
    // the one before it can go next
    if let Some(w) = written.last_mut().filter(|w| w.tab == tab) {
        w.revision = doc.revision();
        doc.set_caret(w.caret.min(doc.len_chars()), false);
    }
    reveal(app, tab);
}

fn file(app: &mut App, ctx: &egui::Context) {
    let Some(f) = &mut app.dictation.file else {
        return;
    };
    let Some(i) = app.tabs.iter().position(|t| t.id == f.tab) else {
        // its document was closed
        app.dictation.file = None;
        app.notify(ctx, "The transcription was cancelled");
        return;
    };
    let doc = &mut app.tabs[i].doc;
    let end = loop {
        match f.job.news.try_recv() {
            Ok(Filed::Progress(done, segments)) => {
                f.done = done;
                let text: String = segments.iter().map(|s| f.writer.next(s)).collect();
                append(doc, &text);
            }
            Ok(Filed::Done(language)) => {
                append(doc, f.writer.end());
                break match language.as_str() {
                    "" => format!("No speech was found in {}", f.name),
                    code => crate::said!("Transcribed {} ({})", f.name, languages::name(code)),
                };
            }
            Ok(Filed::Failed(e)) => break format!("{} could not be transcribed: {e}", f.name),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                break format!("{} could not be transcribed", f.name)
            }
        }
    };
    app.dictation.file = None;
    app.notify(ctx, end);
}

fn download(app: &mut App, ctx: &egui::Context) {
    let Some(d) = &app.dictation.download else {
        return;
    };
    let model = d.model;
    let result = match d.result.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => {
            Err(crate::native_lang::ui("the download stopped").into_owned())
        }
    };
    app.dictation.download = None;
    match result {
        Ok(()) => {
            app.dictation.settings.model = model.id.into();
            app.dictation.save();
            let key = app.shortcut_text.get(&CMD_DICTATE);
            let text = match key {
                Some(k) => format!("The speech model is ready: press {k} to dictate"),
                None => "The speech model is ready".to_string(),
            };
            app.notify(ctx, text);
        }
        Err(e) => {
            app.notify(ctx, crate::said!("Dictation: {e}"));
            app.dictation.error = Some(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Document {
        let mut d = Document::new();
        d.insert(text);
        d
    }

    #[test]
    fn settings_round_trip() {
        let s = Settings {
            model: "base".into(),
            language: "sk".into(),
            microphone: "USB".into(),
            punctuation: Punctuation::Spoken,
            translate: true,
            words: "NotepadEX, Špánik".into(),
            pause: 1.2,
            stop_after: 0,
            format: Format::Srt,
        };
        assert_eq!(Settings::from_json(&s.to_json()), s);
        let d = Settings::default();
        assert_eq!(Settings::from_json(&d.to_json()), d);
        assert_eq!(d.to_json()["pauseSeconds"], 0.8);
        // missing and impossible values
        assert_eq!(Settings::from_json(&json!({})), d);
        let odd = json!({ "pauseSeconds": 99, "stopAfterSeconds": 1_000_000, "fileFormat": "x" });
        let odd = Settings::from_json(&odd);
        assert_eq!((odd.pause, odd.stop_after), (3.0, 3600));
        assert_eq!(odd.format, Format::Text);
    }

    #[test]
    fn dictated_text_joins_the_document() {
        let mut d = doc("Dear John,");
        insert(&mut d, "How are you?", false);
        insert(&mut d, "\nFine.", true);
        // a comma said after a pause takes the place of the full stop
        insert(&mut d, ", thanks", true);
        let eol = d.eol.as_str().to_string();
        assert_eq!(
            d.slice(0, d.len_chars()),
            format!("Dear John, How are you?{eol}Fine, thanks")
        );
        // each is one undo step
        d.undo();
        assert!(d.slice(0, d.len_chars()).ends_with("Fine."));
        d.undo();
        assert_eq!(d.slice(0, d.len_chars()), "Dear John, How are you?");
    }

    #[test]
    fn dictation_replaces_the_selection() {
        let mut d = doc("one two three");
        d.sel.anchor = 4;
        d.sel.caret = 7;
        insert(&mut d, "2", false);
        assert_eq!(d.slice(0, d.len_chars()), "one 2 three");
    }

    #[test]
    fn transcripts_grow_at_the_end() {
        let mut d = Document::new();
        append(&mut d, "One.");
        assert_eq!(d.sel.caret, 4);
        d.set_caret(1, false);
        append(&mut d, " Two.");
        assert_eq!(d.slice(0, d.len_chars()), "One. Two.");
        assert_eq!(d.sel.caret, 1);
    }

    #[test]
    fn commands_are_ours() {
        for (_, id) in MENU {
            assert!(handles(id));
        }
        assert!(!handles(CMD_SETTINGS + 1));
        assert_eq!(palette_entries().count(), MENU.len());
        assert!(default_key(CMD_DICTATE).is_some() && default_key(CMD_SETTINGS).is_none());
    }
}
