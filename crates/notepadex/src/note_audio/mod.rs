//! Edit > Markdown > Record Audio: recordings kept in a note.
//!
//! A recording is an Ogg file next to the note, linked like a picture
//! (`![Recording](recording-….ogg)`), which other note apps and browsers
//! play too. In the note rendered live, and in the Markdown Preview, a
//! player stands in its place ([`ui`]). What was said is written below it
//! by the speech model of Edit > Dictation, on this computer, as a list
//! whose times are links ([`transcript`]): a click plays from there, and
//! the line that is heard is lit. The transcript is text of the note: it
//! can be searched and edited.
//!
//! A video plays in the same way, with its picture above the player
//! ([`film`]).
//!
//! Desktop only.

pub mod film;
mod record;
pub mod transcript;
mod ui;

use crate::app::App;
use crate::dictation::{FileJob, Filed};
use egui::Context;
use nex_speech::player::Player;
use nex_speech::whisper::Segment;
use record::{News, Session};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use transcript::Cue;

pub const CMD_RECORD: i32 = 946_010;
pub const CMD_PLAY: i32 = 946_011;
pub const CMD_TRANSCRIBE: i32 = 946_012;

pub const RECORD_TITLE: &str = "Record Audio";
pub const PLAY_TITLE: &str = "Play or Pause Recording";
pub const TRANSCRIBE_TITLE: &str = "Transcribe Recording";

/// How fast recordings play.
const SPEEDS: [f32; 5] = [1.0, 1.25, 1.5, 2.0, 0.75];

pub use ui::{overlay, player, Act};

/// A recording that is made.
struct Recording {
    session: Session,
    /// The document it goes into.
    tab: u64,
    src: String,
    path: PathBuf,
    /// Its link is in the note.
    placed: bool,
}

struct Playing {
    path: PathBuf,
    /// The document it is in.
    tab: u64,
    player: Player,
}

/// A recording to be written down: its document, link and file.
#[derive(Clone, PartialEq)]
struct Wanted {
    tab: u64,
    src: String,
    path: PathBuf,
}

struct Writing {
    what: Wanted,
    job: FileJob,
    done: f32,
    segments: Vec<Segment>,
}

/// The times linked to in the document, as of a revision of it.
type Cues = (u64, u64, Arc<Vec<Cue>>);

#[derive(Default)]
pub struct NoteAudio {
    recording: Option<Recording>,
    playing: Option<Playing>,
    /// The document whose recordings are looked at.
    pub tab: u64,
    /// Where each recording was left, in seconds.
    left: HashMap<PathBuf, f64>,
    /// Into [`SPEEDS`].
    speed: usize,
    /// How long each is, once that is known.
    lengths: HashMap<PathBuf, Result<Option<f64>, String>>,
    looking: HashMap<PathBuf, Receiver<Result<Option<f64>, String>>>,
    /// The pictures of videos that were played.
    screens: HashMap<PathBuf, film::Screen>,
    writing: Option<Writing>,
    waiting: VecDeque<Wanted>,
    cues: Option<Cues>,
    /// Something to tell the user.
    trouble: Option<String>,
}

impl NoteAudio {
    pub fn transcribing(&self) -> bool {
        self.writing.is_some()
    }

    pub fn is_playing(&self, path: &Path) -> bool {
        self.playing.as_ref().is_some_and(|p| p.path == path)
    }

    /// Where `path` is, in seconds.
    pub fn position(&self, path: &Path) -> f64 {
        match &self.playing {
            Some(p) if p.path == path => p.player.position(),
            _ => self.left.get(path).copied().unwrap_or(0.0),
        }
    }

    /// Plays `path` from `seconds`; what was playing pauses.
    pub fn play(&mut self, ctx: &Context, path: &Path, seconds: f64) {
        self.pause();
        let wake = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        self.left.insert(path.to_path_buf(), seconds);
        let speed = SPEEDS[self.speed];
        let player = match film::shape(ctx, path) {
            Some(shape) => {
                if let Some(s) = self.screens.get_mut(path) {
                    s.jump();
                }
                Player::start_film(path, seconds, speed, shape.seconds, wake)
            }
            None => Player::start(path, seconds, speed, wake),
        };
        self.playing = Some(Playing {
            path: path.to_path_buf(),
            tab: self.tab,
            player,
        });
    }

    pub fn pause(&mut self) {
        if let Some(p) = self.playing.take() {
            self.left.insert(p.path, p.player.position());
        }
    }

    fn toggle(&mut self, ctx: &Context, path: &Path) {
        if self.is_playing(path) {
            self.pause();
        } else {
            let at = self.position(path);
            self.play(ctx, path, at);
        }
    }

    /// Goes to `seconds`; it plays on if it was playing.
    fn seek(&mut self, ctx: &Context, path: &Path, seconds: f64) {
        if self.is_playing(path) {
            self.play(ctx, path, seconds);
        } else {
            self.left.insert(path.to_path_buf(), seconds);
        }
    }

    fn next_speed(&mut self, ctx: &Context) {
        self.speed = (self.speed + 1) % SPEEDS.len();
        if let Some((path, at)) = self
            .playing
            .as_ref()
            .map(|p| (p.path.clone(), p.player.position()))
        {
            self.play(ctx, &path, at);
        }
    }

    /// How long `path` is; asked on a thread the first time.
    fn length(&mut self, ctx: &Context, path: &Path) -> Option<Result<Option<f64>, String>> {
        if let Some(shape) = film::shape(ctx, path) {
            return Some(Ok(shape.seconds));
        }
        if !self.lengths.contains_key(path) {
            let asked = self.looking.entry(path.to_path_buf()).or_insert_with(|| {
                let (send, asked) = std::sync::mpsc::channel();
                let (ctx, path) = (ctx.clone(), path.to_path_buf());
                std::thread::spawn(move || {
                    let sound = nex_speech::audio::Sound::open(&path, 48_000, 2);
                    let _ = send.send(match sound {
                        Ok(s) => Ok(s.seconds),
                        Err(nex_speech::whisper::Error::Failed(e)) => Err(e),
                        Err(_) => Ok(None),
                    });
                    ctx.request_repaint();
                });
                asked
            });
            let known = asked.try_recv().ok()?;
            self.looking.remove(path);
            self.lengths.insert(path.to_path_buf(), known);
        }
        self.lengths.get(path).cloned()
    }

    /// The times document `tab` links to.
    pub fn cues(&mut self, tab: u64, doc: &nex_core::Document) -> Arc<Vec<Cue>> {
        let now = (tab, doc.revision());
        if let Some((t, r, cues)) = &self.cues {
            if (*t, *r) == now {
                return cues.clone();
            }
        }
        let cues = Arc::new(transcript::cues(doc));
        self.cues = Some((now.0, now.1, cues.clone()));
        cues
    }
}

pub fn handles(id: i32) -> bool {
    (CMD_RECORD..=CMD_TRANSCRIBE).contains(&id)
}

pub fn checked(app: &App, id: i32) -> bool {
    id == CMD_RECORD && app.note_audio.recording.is_some()
}

/// The document tab the active editor shows.
fn active_doc(app: &App) -> Option<usize> {
    let i = app.active.min(app.tabs.len().checked_sub(1)?);
    Some(crate::views::document_index(app, i))
}

/// The file a link of document `i` names.
fn file_of(app: &App, i: usize, src: &str) -> Option<PathBuf> {
    let base = crate::cloud::embedded::base(app, i);
    crate::md_images::local_path(&crate::md_images::resolve(src, &base))
}

/// The recording the caret is at, or the last one above it, or the first.
fn near_caret(app: &App) -> Option<Wanted> {
    let i = active_doc(app)?;
    let doc = &app.tabs[i].doc;
    let caret = doc.line_of(doc.sel.caret);
    let of_line = |l: usize| {
        let all = crate::live_images::images_of(&doc.line_text(l));
        all.into_iter().find(|s| crate::live_images::is_sound(s))
    };
    let src = (0..=caret)
        .rev()
        .chain(caret + 1..doc.len_lines())
        .find_map(of_line)?;
    Some(Wanted {
        tab: app.tabs[i].id,
        path: file_of(app, i, &src)?,
        src,
    })
}

pub fn run(app: &mut App, ctx: &Context, id: i32) {
    match id {
        CMD_RECORD => record(app, ctx),
        CMD_PLAY => {
            let playing = app.note_audio.playing.as_ref().map(|p| p.path.clone());
            let near = near_caret(app).map(|w| (w.tab, w.path));
            if let (None, Some((tab, _))) = (&playing, &near) {
                app.note_audio.tab = *tab;
            }
            match playing.or(near.map(|n| n.1)) {
                Some(path) => app.note_audio.toggle(ctx, &path),
                None => app.notify(ctx, "There is no recording in this document"),
            }
        }
        CMD_TRANSCRIBE => match near_caret(app) {
            Some(w) => write_down(app, ctx, w),
            None => app.notify(ctx, "There is no recording in this document"),
        },
        _ => {}
    }
}

/// Starts a recording at the caret, or ends the one that is going on.
fn record(app: &mut App, ctx: &Context) {
    if let Some(r) = &app.note_audio.recording {
        r.session.stop();
        return;
    }
    if !crate::ink::as_live_note(app, ctx, "A recording") {
        return;
    }
    let Some(mut i) = active_doc(app) else { return };
    if app.tabs[i].doc.path.is_none() {
        // the recording is kept next to the note: that needs a place first
        let id = app.tabs[i].id;
        if !app.save_tab(i, false) {
            app.notify(ctx, "Save the note first: a recording is kept next to it");
            return;
        }
        let Some(now) = app.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        i = now;
    }
    let note = app.tabs[i].doc.path.clone();
    let Some(dir) = note.as_deref().and_then(Path::parent) else {
        return;
    };
    let stem = crate::live_images::stamped("recording", crate::platform::clock_secs());
    let path = crate::live_images::free_name(dir, &stem, "ogg");
    let rel = path.strip_prefix(dir).unwrap_or(&path).to_path_buf();
    // one microphone, one listener; and it would hear what plays
    app.dictation.stop();
    app.note_audio.pause();
    let microphone = app.dictation.microphone();
    // the notes go on meanwhile
    app.tab().view.focus = true;
    app.note_audio.recording = Some(Recording {
        session: record::start(ctx, &microphone, path.clone()),
        tab: app.tabs[i].id,
        src: crate::live_images::link_of(&rel),
        path,
        placed: false,
    });
}

/// Puts a recording into the queue of those to be written down.
fn write_down(app: &mut App, ctx: &Context, what: Wanted) {
    if app
        .tabs
        .iter()
        .any(|t| t.id == what.tab && t.view.read_only)
    {
        app.notify(ctx, "The document is read-only");
        return;
    }
    if !app.dictation.ready() {
        crate::dictation::ask_for_model(app, ctx);
        app.notify(ctx, "Choose a speech model: it writes the transcript");
        return;
    }
    let a = &mut app.note_audio;
    let now = a.writing.as_ref().is_some_and(|w| w.what == what);
    if !now && !a.waiting.contains(&what) {
        a.waiting.push_back(what);
    }
}

/// What the player in the note or the preview was asked for.
pub fn act(app: &mut App, ctx: &Context, tab: u64, src: &str, path: &Path, act: Act) {
    let what = Wanted {
        tab,
        src: src.to_string(),
        path: path.to_path_buf(),
    };
    match act {
        Act::Transcribe => write_down(app, ctx, what),
        Act::Cancel => {
            let a = &mut app.note_audio;
            a.waiting.retain(|w| *w != what);
            if a.writing.as_ref().is_some_and(|w| w.what == what) {
                a.writing = None;
            }
        }
    }
}

/// A time of a transcript in document `i` was clicked. False when the link
/// is another kind of link.
pub fn play_link(app: &mut App, ctx: &Context, i: usize, url: &str) -> bool {
    let Some((src, seconds)) = transcript::split_time(url) else {
        return false;
    };
    match file_of(app, i, src) {
        Some(path) => {
            app.note_audio.tab = app.tabs[i].id;
            app.note_audio.play(ctx, &path, seconds);
        }
        // on the web: the browser plays it
        None => crate::netpath::open_link(ctx, url),
    }
    true
}

/// Once a frame.
pub fn frame(app: &mut App, ctx: &Context) {
    recording(app, ctx);
    writing(app, ctx);
    let a = &mut app.note_audio;
    if let Some(p) = a.playing.as_ref().filter(|p| p.player.ended()) {
        a.trouble = p.player.error();
        let path = p.path.clone();
        a.playing = None;
        a.left.remove(&path);
    }
    // a note that is closed is not heard any more
    let open = |tab: u64| app.tabs.iter().any(|t| t.id == tab);
    if a.playing.as_ref().is_some_and(|p| !open(p.tab)) {
        a.pause();
    }
    film::rest(&mut app.note_audio);
    if let Some(t) = app.note_audio.trouble.take() {
        app.notify(ctx, crate::said!("Recording: {t}"));
    }
    ui::bar(app, ctx);
}

fn recording(app: &mut App, ctx: &Context) {
    let Some(r) = &app.note_audio.recording else {
        return;
    };
    let tab = r.tab;
    let i = app.tabs.iter().position(|t| t.id == tab);
    if i.is_none() && !r.session.stopping() {
        // its note was closed: the file is there
        r.session.stop();
    }
    let news = match r.session.news.try_recv() {
        Ok(n) => n,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => {
            News::Failed(crate::native_lang::ui("the recording stopped").into_owned())
        }
    };
    // (more of it in the next frame)
    ctx.request_repaint();
    match news {
        News::Started => {
            let src = r.src.clone();
            if let Some(i) = i {
                let title = format!("![Recording {}]({src})", now());
                crate::ink::insert_line(&mut app.tabs[i].doc, &title);
                if active_doc(app) == Some(i) {
                    app.tab().view.reveal_caret = true;
                }
            }
            if let Some(r) = &mut app.note_audio.recording {
                r.placed = i.is_some();
            }
        }
        News::Warning(text) => app.notify(ctx, text),
        News::Done | News::Failed(_) => {
            let Some(r) = app.note_audio.recording.take() else {
                return;
            };
            let length = r.session.shared.seconds();
            app.note_audio.lengths.remove(&r.path);
            app.note_audio.looking.remove(&r.path);
            let clock = nex_speech::write::clock(length);
            let ready = app.dictation.ready();
            match news {
                News::Failed(e) if r.placed => {
                    app.notify(ctx, format!("The recording ended after {clock}: {e}"))
                }
                News::Failed(e) => {
                    app.notify(ctx, format!("Nothing was recorded: {e}"));
                    return;
                }
                _ if !r.placed => {
                    let path = r.path.display();
                    app.notify(ctx, format!("The recording is in {path}"));
                    return;
                }
                _ if ready => app.notify(ctx, format!("Recorded {clock}; now it is written down")),
                _ => app.notify(ctx, crate::said!("Recorded {clock}")),
            }
            if ready {
                let what = Wanted {
                    tab: r.tab,
                    src: r.src.clone(),
                    path: r.path.clone(),
                };
                write_down(app, ctx, what);
            }
        }
    }
}

/// `2026-12-24 10:15`.
fn now() -> String {
    crate::notes::format_date("YYYY-MM-DD HH:mm", crate::platform::clock_secs())
}

fn writing(app: &mut App, ctx: &Context) {
    if app.note_audio.writing.is_none() {
        let Some(what) = app.note_audio.waiting.pop_front() else {
            return;
        };
        let Some(job) = crate::dictation::write_down(app, ctx, what.path.clone()) else {
            return;
        };
        app.note_audio.writing = Some(Writing {
            what,
            job,
            done: 0.0,
            segments: Vec::new(),
        });
    }
    let Some(w) = &mut app.note_audio.writing else {
        return;
    };
    let end = loop {
        match w.job.news.try_recv() {
            Ok(Filed::Progress(done, mut segments)) => {
                w.done = done;
                w.segments.append(&mut segments);
            }
            Ok(Filed::Done(_)) => break Ok(()),
            Ok(Filed::Failed(e)) => break Err(e),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => break Err("it stopped".to_string()),
        }
    };
    let Some(w) = app.note_audio.writing.take() else {
        return;
    };
    let Some(i) = app.tabs.iter().position(|t| t.id == w.what.tab) else {
        app.notify(
            ctx,
            "The note was closed before its recording was written down",
        );
        return;
    };
    let lines = transcript::lines(&w.what.src, &w.segments);
    match end {
        Err(e) => app.notify(ctx, format!("The recording could not be written down: {e}")),
        Ok(()) if lines.is_empty() => app.notify(ctx, "No speech was found in the recording"),
        Ok(()) => {
            if transcript::place(&mut app.tabs[i].doc, &w.what.src, &lines) {
                app.notify(
                    ctx,
                    "The transcript is below the recording: click a time to hear it",
                );
            } else {
                app.notify(ctx, "The recording is not in the note any more");
            }
        }
    }
}

/// The program ends: a recording is finished first.
pub fn on_exit(app: &mut App) {
    // (dropping it waits for its file)
    app.note_audio.recording = None;
    app.note_audio.playing = None;
}

/// Pauses the recording that is made, or goes on with it.
fn hold(r: &Recording) {
    r.session.shared.paused.fetch_xor(true, Relaxed);
}
