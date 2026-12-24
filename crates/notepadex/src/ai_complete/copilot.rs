//! GitHub Copilot as what completes: its language server (`nex_lsp::copilot`),
//! signing in to GitHub in the settings window, and what it hears of the
//! completions it gave: shown, taken, taken in part.
//!
//! Nothing is downloaded or started before Copilot is chosen there. The
//! server gets the document a completion is asked in and keeps those of the
//! open tabs it got before; closing a tab makes it forget the document.

use super::{tell, AiComplete, Pending};
use crate::app::App;
use crate::editor::Ghost;
use egui::RichText;
use nex_lsp::copilot::{self as server, Ask, Client, Doc, Event, Item, Launch, Options, State};
use nex_lsp::Position;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

/// Larger documents are not sent.
const MAX_BYTES: usize = 2 << 20;
/// A server that ended is not started again by typing for this long.
const REST_SECONDS: f64 = 60.0;
/// Where an account gets Copilot (there is a free plan).
const PLANS: &str = "https://github.com/settings/copilot";

/// A completion on the screen, for the reports about it.
struct Shown {
    tab_id: u64,
    item: Item,
    /// The completion as offered, in UTF-16 units: what was before the
    /// caret already, and the grey text.
    before: u32,
    len: u32,
    /// Lines were left off ("Lines at most").
    cut: bool,
}

struct Install {
    done: Receiver<Result<PathBuf, String>>,
    /// Bytes so far, and of all of it.
    bytes: Arc<(AtomicU64, AtomicU64)>,
}

struct Question {
    id: serde_json::Value,
    text: String,
    actions: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Copilot {
    client: Option<Client>,
    state: Option<State>,
    /// The server's program, once looked for.
    program: Option<Option<PathBuf>>,
    install: Option<Install>,
    /// Sign in as soon as the server says that nobody is.
    sign_in: bool,
    /// The code was copied and GitHub opened.
    waiting: bool,
    /// When the server ended by itself.
    stopped: Option<f64>,
    /// The folders the server knows.
    folders: Vec<PathBuf>,
    shown: Option<Shown>,
    questions: Vec<Question>,
    /// The Enterprise address as it is typed.
    github: Option<String>,
    /// What the tests talk to in place of the program.
    #[cfg(test)]
    pub stand_in: Option<Launch>,
}

fn install_dir() -> PathBuf {
    crate::lsp::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("lsp-servers")
}

fn units(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

/// `octo.ghe.com/` → `https://octo.ghe.com`; github.com itself → empty.
fn enterprise_url(text: &str) -> String {
    let t = text.trim().trim_end_matches('/');
    let t = match t.split_once("://") {
        Some(_) => t.to_string(),
        None if t.is_empty() => String::new(),
        None => format!("https://{t}"),
    };
    if t == "https://github.com" {
        String::new()
    } else {
        t
    }
}

impl Copilot {
    fn find(&mut self) -> Option<PathBuf> {
        self.program
            .get_or_insert_with(|| server::find(&install_dir()))
            .clone()
    }

    fn launch(&mut self) -> Option<Launch> {
        #[cfg(test)]
        if self.stand_in.is_some() {
            return self.stand_in.take();
        }
        self.find().map(|p| Launch::Program(p, install_dir()))
    }

    /// Starts the server, if it is installed and does not run.
    fn start(&mut self, ctx: &egui::Context, github: &str, folders: &[PathBuf]) {
        if self.client.is_some() {
            return;
        }
        let Some(launch) = self.launch() else {
            return;
        };
        self.stopped = None;
        self.folders = folders.to_vec();
        let options = Options {
            version: env!("CARGO_PKG_VERSION").into(),
            enterprise: github.to_string(),
            folders: local(folders),
        };
        let wake = ctx.clone();
        self.state = Some(State::Starting);
        self.client = Some(Client::start(launch, options, move || {
            wake.request_repaint();
        }));
    }

    fn send(&self, ask: Ask) {
        if let Some(c) = &self.client {
            c.send(ask);
        }
    }

    fn install(&mut self, ctx: &egui::Context) {
        let (tx, done) = channel();
        let bytes = Arc::new((AtomicU64::new(0), AtomicU64::new(0)));
        let seen = bytes.clone();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let result = server::download(&install_dir(), |n, all| {
                seen.0.store(n, Ordering::Relaxed);
                seen.1.store(all, Ordering::Relaxed);
                wake.request_repaint();
            });
            let _ = tx.send(result);
            wake.request_repaint();
        });
        self.install = Some(Install { done, bytes });
    }
}

/// The folders that are on this computer.
fn local(folders: &[PathBuf]) -> Vec<PathBuf> {
    folders.iter().filter(|f| f.is_dir()).cloned().collect()
}

/// Whether completions can come, as far as is known without waiting.
pub(super) fn ready(app: &mut App) -> bool {
    let c = &mut app.ai_complete.copilot;
    match &c.state {
        Some(State::SignedIn(_) | State::Starting) => true,
        Some(_) => false,
        None => c.find().is_some(),
    }
}

/// Every frame: what the server says, and what became of a completion.
pub(super) fn frame(app: &mut App, ctx: &egui::Context) {
    if !app.ai_complete.by_copilot() {
        let c = &mut app.ai_complete.copilot;
        if c.client.take().is_some() {
            c.state = None;
            c.shown = None;
            c.questions.clear();
            app.ai_complete.pending = None;
        }
        return;
    }
    report(app);
    let a = &mut app.ai_complete;
    if let Some(done) = a
        .copilot
        .install
        .as_ref()
        .and_then(|i| i.done.try_recv().ok())
    {
        a.copilot.install = None;
        a.copilot.program = None;
        match done {
            Ok(_) => a.error = None,
            Err(e) => {
                a.copilot.sign_in = false;
                a.error = Some(format!("Copilot could not be installed: {e}"));
            }
        }
    }
    let now = ctx.input(|i| i.time);
    let resting = a.copilot.stopped.is_some_and(|t| now - t < REST_SECONDS);
    if (a.window || a.settings.enabled) && !resting {
        let github = a.settings.github.clone();
        a.copilot.start(ctx, &github, &app.panels.folders);
    }
    if a.copilot.client.is_some() && a.copilot.folders != app.panels.folders {
        a.copilot.folders = app.panels.folders.clone();
        a.copilot.send(Ask::Folders(local(&app.panels.folders)));
    }
    let events = a.copilot.client.as_ref().map_or(Vec::new(), Client::poll);
    for e in events {
        receive(app, ctx, e, now);
    }
    question(app, ctx);
}

fn receive(app: &mut App, ctx: &egui::Context, e: Event, now: f64) {
    let a = &mut app.ai_complete;
    let c = &mut a.copilot;
    match e {
        Event::State(s) => {
            if s == State::SignedOut && std::mem::take(&mut c.sign_in) {
                c.send(Ask::SignIn);
            }
            if !matches!(s, State::Code { .. }) {
                c.waiting = false;
            }
            if matches!(s, State::SignedIn(_)) {
                c.sign_in = false;
                a.error = None;
                a.error_told = false;
            }
            c.state = Some(s);
        }
        Event::Failed(e) => a.error = Some(e),
        Event::OpenUrl(url) => {
            if let Err(e) = crate::platform::open_url(ctx, &url) {
                a.error = Some(format!(
                    "The browser could not be opened ({e}). Go to {url}"
                ));
            }
        }
        Event::Message(t) => app.notify(ctx, format!("GitHub Copilot: {t}")),
        Event::Question { id, text, actions } => c.questions.push(Question { id, text, actions }),
        Event::Stopped(why) => {
            c.client = None;
            c.state = None;
            c.stopped = Some(now);
            // it may have been removed
            c.program = None;
            c.questions.clear();
            a.pending = None;
            let why = if why.is_empty() {
                "GitHub Copilot's language server stopped.".to_string()
            } else {
                format!("GitHub Copilot's language server stopped: {why}")
            };
            tell(app, ctx, why);
        }
        Event::Completions(id, result) => {
            let Some(p) = a.pending.take_if(|p| p.id == id) else {
                return;
            };
            match result {
                Ok(items) => {
                    a.error = None;
                    a.error_told = false;
                    show(app, ctx, &p, items);
                }
                Err(e) => tell(app, ctx, e),
            }
        }
    }
}

/// Offers the first completion that goes in at the caret.
fn show(app: &mut App, ctx: &egui::Context, p: &Pending, items: Vec<Item>) {
    let Some(i) = app.tabs.iter().position(|t| t.id == p.tab_id) else {
        return;
    };
    let di = crate::views::document_index(app, i);
    let doc = &app.tabs[di].doc;
    if doc.revision() != p.revision || doc.sel.caret != p.caret {
        return;
    }
    let line = doc.line_of(p.caret);
    let start = doc.line_start(line);
    let text = doc.slice(start, doc.line_end(line));
    let found = items.into_iter().find_map(|item| {
        let at = item.at_caret(line as u32, &text, p.caret - start)?;
        Some((item, at))
    });
    let Some((item, (text, over, before))) = found else {
        return;
    };
    let max = app.ai_complete.settings.max_lines.max(1) as usize;
    let lines: Vec<&str> = text.split('\n').collect();
    let cut = lines.len() > max;
    let text = lines[..lines.len().min(max)].join("\n");
    if text.trim().is_empty() {
        return;
    }
    let c = &mut app.ai_complete.copilot;
    c.send(Ask::Shown(item.clone()));
    c.shown = Some(Shown {
        tab_id: p.tab_id,
        item,
        before,
        len: units(&text),
        cut,
    });
    app.tabs[i].view.ghost = Some(Ghost {
        at: p.caret,
        revision: p.revision,
        text,
        over,
    });
    ctx.request_repaint();
}

/// Tells Copilot when Tab or Ctrl+Right took a completion.
fn report(app: &mut App) {
    let c = &mut app.ai_complete.copilot;
    let Some(s) = &c.shown else {
        return;
    };
    let Some(tab) = app.tabs.iter_mut().find(|t| t.id == s.tab_id) else {
        c.shown = None;
        return;
    };
    let taken = std::mem::take(&mut tab.view.ghost_taken);
    let left = tab.view.ghost.as_ref().map(|g| units(&g.text));
    if taken {
        let ask = match left {
            None if !s.cut => Ask::Accepted(s.item.clone()),
            left => Ask::Partly(
                s.item.clone(),
                s.before + s.len.saturating_sub(left.unwrap_or(0)),
            ),
        };
        c.send(ask);
    }
    if left.is_none() {
        c.shown = None;
    }
}

/// Asks for a completion at the caret of tab `i`.
pub(super) fn ask(app: &mut App, ctx: &egui::Context, i: usize, forced: bool) {
    if forced {
        let github = app.ai_complete.settings.github.clone();
        let folders = app.panels.folders.clone();
        app.ai_complete.copilot.start(ctx, &github, &folders);
    }
    let c = &mut app.ai_complete.copilot;
    let problem = match &c.state {
        Some(State::SignedIn(_) | State::Starting) => None,
        Some(State::NoAccess(why)) => Some(why.clone()),
        Some(_) => Some(
            "Sign in to GitHub in Edit > AI Completion > AI Completion Settings to use Copilot."
                .to_string(),
        ),
        // it stopped, which was said
        None if c.stopped.is_some() => return,
        None => Some(
            "Install GitHub Copilot in Edit > AI Completion > AI Completion Settings.".to_string(),
        ),
    };
    if let Some(p) = problem {
        return tell(app, ctx, p);
    }
    let di = crate::views::document_index(app, i);
    let indent = crate::lang_prefs::active_indent(app);
    let language = crate::lsp::language_of(app, i);
    let uri = |t: &crate::app::Tab| server::uri_of(t.doc.path.as_deref(), t.id);
    let tab = &app.tabs[di];
    let doc = &tab.doc;
    if doc.len_bytes() > MAX_BYTES {
        if forced {
            app.notify(ctx, "AI completion: the document is too large for Copilot");
        }
        return;
    }
    let caret = doc.sel.caret;
    let line = doc.line_of(caret);
    let request = Doc {
        uri: uri(tab),
        language_id: nex_lsp::servers::language_id(language, doc.path.as_deref()),
        text: crate::lsp::later(doc),
        at: Position {
            line: line as u32,
            character: units(&doc.slice(doc.line_start(line), caret)),
        },
        tab_size: indent.size as u32,
        insert_spaces: indent.spaces,
    };
    let (tab_id, revision) = (app.tabs[i].id, doc.revision());
    let open = app.tabs.iter().map(uri).collect();
    let a = &mut app.ai_complete;
    let id = a.next_id;
    a.next_id += 1;
    a.pending = Some(Pending {
        id,
        tab_id,
        revision,
        caret,
        chat: false,
        around: Default::default(),
    });
    // a key pressed in another completion is not about the next one
    app.tabs[i].view.ghost_taken = false;
    app.ai_complete.copilot.send(Ask::Complete {
        id,
        doc: request,
        invoked: forced,
        open,
    });
}

/// What GitHub asks (about the account or the plan), in a window.
fn question(app: &mut App, ctx: &egui::Context) {
    let theme = app.theme;
    let c = &mut app.ai_complete.copilot;
    let Some(q) = c.questions.first() else {
        return;
    };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("GitHub Copilot")
        .id(egui::Id::unique("copilot_question"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .frame(egui::Frame::window(&ctx.global_style()).fill(theme.dialog_bg))
        .show(ctx, |ui| {
            ui.visuals_mut().override_text_color = Some(theme.text);
            ui.label(&q.text);
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                for a in &q.actions {
                    if ui.button(a).clicked() {
                        answer = Some(Some(a.clone()));
                    }
                }
                if q.actions.is_empty() && ui.button("OK").clicked() {
                    answer = Some(None);
                }
            });
        });
    if !open {
        answer = Some(None);
    }
    if let Some(answer) = answer {
        let q = c.questions.remove(0);
        c.send(Ask::Answer(q.id, answer));
    }
}

/// The settings window's part for Copilot, below the choice of what
/// completes.
pub(super) fn settings(ui: &mut egui::Ui, a: &mut AiComplete) {
    let ctx = ui.ctx().clone();
    egui::Grid::new("copilot_grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("GitHub account:");
            ui.vertical(|ui| account(ui, a, &ctx));
            ui.end_row();

            let label = ui.label("GitHub address:");
            let c = &mut a.copilot;
            let text = c.github.get_or_insert_with(|| a.settings.github.clone());
            let r = ui
                .add(
                    egui::TextEdit::singleline(text)
                        .hint_text("https://github.com")
                        .desired_width(260.0),
                )
                .labelled_by(label.id)
                .on_hover_text("Change it if your Copilot is on a GitHub Enterprise server");
            if r.lost_focus() {
                let url = enterprise_url(text);
                c.github = None;
                if url != a.settings.github {
                    a.settings.github.clone_from(&url);
                    c.send(Ask::Enterprise(url));
                }
            }
            ui.end_row();

            super::pace_rows(ui, &mut a.settings);
        });
    ui.add_space(6.0);
    ui.label(
        RichText::new(
            "Tab takes a completion, Ctrl+Right its next word, Esc drops it. \
             Alt+\\ asks at once. Copilot needs a GitHub account with a Copilot plan; \
             there is a free one. The documents you complete in are sent to GitHub.",
        )
        .small()
        .weak(),
    );
}

/// Installing, signing in and who is signed in.
fn account(ui: &mut egui::Ui, a: &mut AiComplete, ctx: &egui::Context) {
    let c = &mut a.copilot;
    if let Some(i) = &c.install {
        let (n, all) = (
            i.bytes.0.load(Ordering::Relaxed),
            i.bytes.1.load(Ordering::Relaxed),
        );
        let mb = |n: u64| n / 1_000_000;
        ui.add(
            egui::ProgressBar::new(if all == 0 { 0.0 } else { n as f32 / all as f32 })
                .desired_width(260.0)
                .text(if all == 0 {
                    "Downloading…".to_string()
                } else {
                    format!("Downloading… {} of {} MB", mb(n), mb(all))
                }),
        );
        return;
    }
    match c.state.clone() {
        None if c.stopped.is_some() => {
            ui.label("Copilot's language server stopped.");
            if ui.button("Start Again").clicked() {
                c.stopped = None;
                a.error = None;
            }
        }
        None if c.find().is_none() => {
            if ui
                .button("Install and Sign In")
                .on_hover_text("Downloads GitHub's Copilot language server from npm")
                .clicked()
            {
                a.error = None;
                c.sign_in = true;
                c.install(ctx);
            }
            ui.label(RichText::new("Downloads about 150 MB.").small().weak());
        }
        None | Some(State::Starting) => {
            ui.label("Starting…");
        }
        Some(State::SignedOut) => {
            if ui.button("Sign In to GitHub").clicked() {
                a.error = None;
                c.send(Ask::SignIn);
            }
        }
        Some(State::Code { code, uri }) => {
            ui.horizontal(|ui| {
                ui.label("Your code:");
                ui.add(
                    egui::Label::new(RichText::new(&code).monospace().strong()).selectable(true),
                );
            });
            if ui
                .button(if c.waiting {
                    "Copy Code Again"
                } else {
                    "Copy Code and Open GitHub"
                })
                .clicked()
            {
                ctx.copy_text(code);
                if !c.waiting {
                    c.waiting = true;
                    c.send(Ask::EnterCode);
                }
            }
            if c.waiting {
                ui.label(
                    RichText::new(format!("Enter the code at {uri}. Waiting for GitHub…"))
                        .small()
                        .weak(),
                );
            }
        }
        Some(State::SignedIn(user)) => {
            ui.horizontal(|ui| {
                ui.label(if user.is_empty() {
                    "Signed in".to_string()
                } else {
                    format!("Signed in as {user}")
                });
                if ui.button("Sign Out").clicked() {
                    c.send(Ask::SignOut);
                }
            });
        }
        Some(State::NoAccess(why)) => {
            ui.add(egui::Label::new(why).wrap());
            ui.horizontal(|ui| {
                if ui.button("Copilot Plans on GitHub").clicked() {
                    if let Err(e) = crate::platform::open_url(ctx, PLANS) {
                        a.error = Some(format!("{PLANS}: {e}"));
                    }
                }
                if ui.button("Sign Out").clicked() {
                    c.send(Ask::SignOut);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enterprise_addresses() {
        assert_eq!(enterprise_url(" octo.ghe.com/ "), "https://octo.ghe.com");
        assert_eq!(enterprise_url("http://box"), "http://box");
        assert_eq!(enterprise_url("https://github.com/"), "");
        assert_eq!(enterprise_url("github.com"), "");
        assert_eq!(enterprise_url(""), "");
    }
}
