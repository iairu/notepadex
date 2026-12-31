//! The built-in AI (nex-offline): small models that run inside NotepadEX,
//! for the completions as you type and Search by Meaning, without Ollama.
//!
//! * No model comes with the program, and none is downloaded by itself:
//!   only [`Offline::download`], which a click on a Download button calls,
//!   goes online. A model that is chosen in the settings but not on this
//!   computer is an error that says so.
//! * The models are in this computer's settings folder, never in the one
//!   shared between computers.
//! * A model is loaded when it is first needed, and let go of when it was
//!   not used for a while, since it takes a gigabyte or two of memory.

use crate::app::App;
use crate::drives::Look;
use crate::theme::Theme;
use egui::{RichText, Ui};
use nex_offline::complete::{Completer, Request};
use nex_offline::models::{ModelInfo, Stop, COMPLETE, SEARCH};
use nex_offline::search::Embedder;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// A model not used for this long is let go of.
const IDLE: Duration = Duration::from_secs(10 * 60);

/// The folder the models are downloaded into.
pub fn models_dir() -> PathBuf {
    match std::env::var_os("NOTEPADEX_AI_MODELS") {
        Some(dir) => dir.into(),
        None => crate::app::local_config_dir().join("ai-models"),
    }
}

/// Whether a model is there, and whether some of it is.
type There = (bool, bool);

/// By model: what was found last. Its files are looked at by another thread,
/// as the panels ask in every frame.
static THERE: Mutex<BTreeMap<&'static str, (There, Look<There>)>> = Mutex::new(BTreeMap::new());

fn there(m: &'static ModelInfo) -> There {
    let dir = models_dir();
    let mut all = lock(&THERE);
    let (known, look) = all.entry(m.id).or_default();
    let news = look.again(&dir, Duration::from_secs(1), || {
        let (dir, before) = (dir.clone(), *known);
        move || Some((m.ready(&dir), m.begun(&dir))).filter(|now| *now != before)
    });
    *known = news.unwrap_or(*known);
    *known
}

/// The files of the models were changed here.
fn changed() {
    lock(&THERE).clear();
}

pub fn is_ready(m: &'static ModelInfo) -> bool {
    there(m).0
}

/// 98 MB, 1.9 GB
pub fn size(m: &ModelInfo) -> String {
    match m.size() {
        n if n >= 1_000_000_000 => format!("{:.1} GB", n as f64 / 1e9),
        n => format!("{:.0} MB", n as f64 / 1e6),
    }
}

// ----- the models in use -------------------------------------------------------------

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A model in memory: which one, and when it was last used.
struct Loaded<T> {
    model: Mutex<Option<(&'static str, Arc<T>)>>,
    used: Mutex<Option<Instant>>,
}

impl<T: Send + Sync + 'static> Loaded<T> {
    const fn none() -> Self {
        Loaded {
            model: Mutex::new(None),
            used: Mutex::new(None),
        }
    }

    /// The model `id`, loaded with `load` when it is not there yet.
    fn get(
        &self,
        id: &'static str,
        load: impl FnOnce() -> Result<T, String>,
    ) -> Result<Arc<T>, String> {
        let mut model = lock(&self.model);
        let there = model.as_ref().filter(|(name, _)| *name == id);
        let got = match there {
            Some((_, m)) => m.clone(),
            None => {
                // two do not have to fit into the memory
                *model = None;
                let m = Arc::new(load()?);
                *model = Some((id, m.clone()));
                m
            }
        };
        self.touch();
        Ok(got)
    }

    fn touch(&self) {
        *lock(&self.used) = Some(Instant::now());
    }

    /// On a thread: a model that is being loaded is waited for.
    fn let_go(&'static self) {
        *lock(&self.used) = None;
        std::thread::spawn(|| *lock(&self.model) = None);
    }

    /// Lets go of a model that was not used for `idle`.
    fn free(&'static self, idle: Duration) {
        if lock(&self.used).is_some_and(|used| used.elapsed() >= idle) {
            self.let_go();
        }
    }

    /// Lets go of a model not used for a while; else how long until then.
    fn rest(&'static self) -> Option<Duration> {
        let idle = (*lock(&self.used))?.elapsed();
        if idle >= IDLE {
            self.let_go();
            return None;
        }
        Some(IDLE - idle)
    }
}

static COMPLETER: Loaded<Mutex<Completer>> = Loaded::none();
static EMBEDDER: Loaded<Embedder> = Loaded::none();

/// Lets go of the models that were not used for `idle`.
pub fn free(idle: Duration) {
    COMPLETER.free(idle);
    EMBEDDER.free(idle);
}

/// The completion that is waited for; 0: none.
static WANTED: AtomicU64 = AtomicU64::new(0);

/// Gives up the completion that is being written. What was read of the
/// document is kept for the next one.
pub fn cancel() {
    WANTED.store(0, Relaxed);
}

/// Writes a completion on a thread of its own. A newer one takes its
/// place; then `done` is not called.
pub fn complete(
    model: &'static ModelInfo,
    request: Request,
    done: impl FnOnce(Result<String, String>) + Send + 'static,
) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Relaxed);
    WANTED.store(id, Relaxed);
    std::thread::spawn(move || {
        let wanted = || WANTED.load(Relaxed) == id;
        let r = COMPLETER
            .get(model.id, || {
                Completer::load(model, &models_dir()).map(Mutex::new)
            })
            .and_then(|m| lock(&m).complete(&request, &wanted));
        COMPLETER.touch();
        if !wanted() {
            return;
        }
        match r {
            Ok(Some(text)) => done(Ok(text)),
            Ok(None) => {}
            Err(e) => done(Err(e)),
        }
    });
}

/// The vectors of `texts` for Search by Meaning; `question`: the user waits
/// for it.
pub fn embed(texts: &[String], question: bool) -> Result<Vec<Vec<f32>>, String> {
    let model = EMBEDDER.get(SEARCH.id, || Embedder::load(&models_dir()))?;
    let out = texts.iter().map(|t| model.embed(t, question)).collect();
    EMBEDDER.touch();
    out
}

// ----- downloads ---------------------------------------------------------------------

/// A model being downloaded. Dropping it cancels; what there is so far is
/// kept for the next time.
struct Download {
    model: &'static ModelInfo,
    /// The bytes there are.
    have: Arc<AtomicU64>,
    result: Receiver<Result<(), String>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Download {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

/// The downloads of the built-in models.
#[derive(Default)]
pub struct Offline {
    download: Option<Download>,
    /// What went wrong with the last one: the model and why.
    error: Option<(&'static str, String)>,
}

/// What a row of the model list was asked to do.
#[derive(Clone, Copy)]
pub enum Ask {
    Download(&'static ModelInfo),
    Cancel,
    Delete(&'static ModelInfo),
}

impl Offline {
    pub fn act(&mut self, ctx: &egui::Context, ask: Ask) {
        match ask {
            Ask::Download(m) => self.download(ctx, m),
            Ask::Cancel => self.download = None,
            Ask::Delete(m) => {
                self.error = None;
                if m.id == SEARCH.id {
                    EMBEDDER.let_go();
                } else {
                    cancel();
                    COMPLETER.let_go();
                }
                if let Err(e) = m.delete(&models_dir()) {
                    self.error = Some((m.id, format!("The model cannot be deleted: {e}")));
                }
                changed();
            }
        }
    }

    /// The only place a model comes from the internet.
    fn download(&mut self, ctx: &egui::Context, model: &'static ModelInfo) {
        let (send, result) = channel();
        let have = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (ctx, count, stop) = (ctx.clone(), have.clone(), cancel.clone());
        std::thread::spawn(move || {
            let mut drawn = Instant::now();
            let r = model.download(&models_dir(), &mut |n| {
                count.store(n, Relaxed);
                if drawn.elapsed() > Duration::from_millis(100) {
                    drawn = Instant::now();
                    ctx.request_repaint();
                }
                !stop.load(Relaxed)
            });
            // (one that was cancelled is not listened to)
            let _ = send.send(r.map_err(|e| match e {
                Stop::Failed(e) => e,
                Stop::Cancelled => "cancelled".into(),
            }));
            ctx.request_repaint();
        });
        self.error = None;
        self.download = Some(Download {
            model,
            have,
            result,
            cancel,
        });
    }

    /// The model whose download ended well, once.
    fn finished(&mut self) -> Option<&'static ModelInfo> {
        let d = self.download.as_ref()?;
        let model = d.model;
        let r = match d.result.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                Err(crate::native_lang::ui("the download stopped").into_owned())
            }
        };
        self.download = None;
        changed();
        match r {
            Ok(()) => Some(model),
            Err(e) => {
                self.error = Some((model.id, e));
                None
            }
        }
    }

    /// Download, or how far it is, or Delete: the end of a model's row.
    pub fn buttons(&self, ui: &mut Ui, m: &'static ModelInfo) -> Option<Ask> {
        let mut ask = None;
        match &self.download {
            Some(d) if d.model.id == m.id => {
                let part = d.have.load(Relaxed) as f32 / m.size() as f32;
                ui.add(
                    egui::ProgressBar::new(part)
                        .desired_width(110.0)
                        .text(format!("{:.0}%", part * 100.0)),
                );
                if ui.button("Cancel").clicked() {
                    ask = Some(Ask::Cancel);
                }
            }
            other => {
                let ready = is_ready(m);
                if !ready {
                    let begun = there(m).1;
                    let text = match begun {
                        true => "Go On Downloading",
                        false => "Download",
                    };
                    let button = ui.add_enabled(other.is_none(), egui::Button::new(text));
                    if button
                        .on_hover_text(format!("{} from huggingface.co, once", size(m)))
                        .clicked()
                    {
                        ask = Some(Ask::Download(m));
                    }
                    if !begun {
                        return ask;
                    }
                }
                if ui
                    .button("Delete")
                    .on_hover_text("Delete the model from this computer")
                    .clicked()
                {
                    ask = Some(Ask::Delete(m));
                }
            }
        }
        ask
    }

    pub fn error_line(&self, ui: &mut Ui, m: &ModelInfo, t: &Theme) {
        if let Some((_, e)) = self.error.as_ref().filter(|(id, _)| *id == m.id) {
            ui.add(egui::Label::new(RichText::new(e).small().color(t.error)).wrap());
        }
    }

    /// The models that complete, in the settings of the completions;
    /// `chosen` is the one in use.
    pub fn completion_models(&self, ui: &mut Ui, t: &Theme, chosen: &mut String) -> Option<Ask> {
        let mut ask = None;
        for m in COMPLETE {
            ui.horizontal(|ui| {
                let title = format!("{} ({})", m.title, size(m));
                let ready = is_ready(m);
                let on = ready && chosen == m.id;
                if ui
                    .add_enabled(ready, egui::RadioButton::new(on, title))
                    .on_disabled_hover_text("Download it first")
                    .clicked()
                {
                    *chosen = m.id.to_string();
                }
                ask = self.buttons(ui, m).or(ask);
            });
            ui.indent(m.id, |ui| {
                ui.label(RichText::new(m.note).small().color(t.dim_text));
                self.error_line(ui, m, t);
            });
        }
        ask
    }
}

/// Every frame: a download that ended, and models that are not needed.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if let Some(m) = app.offline.finished() {
        if m.id == SEARCH.id {
            app.semantic.built_in_ready();
        } else {
            app.ai_complete.built_in_ready(m);
        }
        app.notify(ctx, format!("{} is ready: it works offline", m.title));
    } else if let (None, Some((_, e))) = (&app.offline.download, &app.offline.error) {
        // once: the error itself stays beside the model
        let told = egui::Id::unique("offline_error_told");
        if ctx.data(|d| d.get_temp::<String>(told)).as_ref() != Some(e) {
            let e = e.clone();
            ctx.data_mut(|d| d.insert_temp(told, e.clone()));
            app.notify(ctx, crate::said!("Built-in AI: {e}"));
        }
    }
    for wait in [COMPLETER.rest(), EMBEDDER.rest()].into_iter().flatten() {
        ctx.request_repaint_after(wait);
    }
}
