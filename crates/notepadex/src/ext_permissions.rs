//! What Zed extensions may do: before one downloads something, sends data
//! or starts a program, a question in the corner asks.
//!
//! * An answer covers what the question names (nex_ext_host::permissions):
//!   a site or repository, an npm package, a program. "Allow Everything"
//!   covers all that the extension asks for.
//! * The extension waits for the answer on its own thread. A question that
//!   is closed means no until NotepadEX starts again.
//! * Answers are kept in `extension-permissions.json` in this computer's
//!   settings folder, never in a synced one. Zed Extensions > Extension
//!   Permissions lists them. They go when the extension is uninstalled.
//!   The web app has them in the browser's storage.
//!
//! The settings file of extensions names context servers of the user's
//! own: those start without a question.

use crate::app::App;
use crate::ext_review::{one_line, plain};
use egui::RichText;
use nex_ext::permissions::{text, Access, Request};
#[cfg(not(target_arch = "wasm32"))]
use nex_ext_host::ExtensionInfo;
use std::collections::{BTreeMap, HashSet};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;
use web_time::Instant;

pub const WINDOW_TITLE: &str = "Extension Permissions";

// ----- the answers ----------------------------------------------------------

/// The answers about one extension.
#[derive(Debug, Clone, Default, PartialEq)]
struct Answers {
    /// Its name, for the list.
    name: String,
    /// It may do everything.
    all: bool,
    /// What it may and may not do: the kind and what the question named.
    each: BTreeMap<(Access, String), bool>,
}

/// By extension id.
type Kept = BTreeMap<String, Answers>;

fn parse(text: &str) -> Kept {
    let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    (v["extensions"].as_object().into_iter().flatten())
        .map(|(id, e)| {
            let mut answers = Answers {
                name: e["name"].as_str().unwrap_or(id).to_string(),
                all: e["everything"].as_bool().unwrap_or(false),
                each: BTreeMap::new(),
            };
            for access in Access::ALL {
                for (what, yes) in e[access.id()].as_object().into_iter().flatten() {
                    if let Some(yes) = yes.as_bool() {
                        answers.each.insert((access, what.clone()), yes);
                    }
                }
            }
            (id.clone(), answers)
        })
        .collect()
}

fn to_text(kept: &Kept) -> String {
    let mut extensions = serde_json::Map::new();
    for (id, a) in kept {
        let mut e = serde_json::json!({ "name": a.name, "everything": a.all });
        for ((access, what), yes) in &a.each {
            e[access.id()][what] = (*yes).into();
        }
        extensions.insert(id.clone(), e);
    }
    serde_json::to_string_pretty(&serde_json::json!({ "extensions": extensions }))
        .unwrap_or_default()
}

fn decision(kept: &Kept, id: &str, request: &Request) -> Option<bool> {
    let a = kept.get(id)?;
    // a "no" to one thing wins over "everything"
    match a.each.get(&(request.access, request.what.clone())) {
        Some(yes) => Some(*yes),
        None => a.all.then_some(true),
    }
}

/// Where the answers are kept: not with the settings, which are synced.
#[cfg(not(target_arch = "wasm32"))]
mod store {
    use std::path::PathBuf;

    pub fn file() -> PathBuf {
        crate::app::local_config_dir().join("extension-permissions.json")
    }

    pub fn read() -> String {
        std::fs::read_to_string(file()).unwrap_or_default()
    }

    pub fn write(text: &str) -> std::io::Result<()> {
        let path = file();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        nex_core::safe_write::write(path, text)
    }
}

#[cfg(target_arch = "wasm32")]
mod store {
    const KEY: &str = "notepadex-extension-permissions";

    pub fn file() -> std::path::PathBuf {
        "Extension Permissions".into()
    }

    pub fn read() -> String {
        crate::platform::storage_get(KEY).unwrap_or_default()
    }

    pub fn write(text: &str) -> std::io::Result<()> {
        if crate::platform::storage_set(KEY, text) {
            Ok(())
        } else {
            Err(std::io::Error::other("the browser storage is full"))
        }
    }
}
use store::file;

/// As the file has them now, with the answers given in other windows.
fn read() -> Kept {
    parse(&store::read())
}

/// Changes the file.
fn change(edit: impl FnOnce(&mut Kept)) -> std::io::Result<()> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let mut kept = read();
    edit(&mut kept);
    store::write(&to_text(&kept))
}

/// Whether an extension may do all it asks for.
pub fn allows_everything(id: &str) -> bool {
    read().get(id).is_some_and(|a| a.all)
}

/// An uninstalled extension: another one of that id asks anew.
pub fn forget(id: &str) {
    if read().contains_key(id) {
        let _ = change(|k| {
            k.remove(id);
        });
    }
}

// ----- asking ----------------------------------------------------------------

struct Question {
    id: String,
    name: String,
    request: Request,
    /// Who waits for the answer.
    waiting: Vec<Waiting>,
}

#[cfg(not(target_arch = "wasm32"))]
type Waiting = Box<dyn FnOnce(bool) + Send>;
/// (the web app has one thread)
#[cfg(target_arch = "wasm32")]
type Waiting = OneThread<Box<dyn FnOnce(bool)>>;

#[cfg(target_arch = "wasm32")]
struct OneThread<T>(T);
// SAFETY: the web app is built without threads (no shared memory), so what
// is made on one is never on another.
#[cfg(target_arch = "wasm32")]
unsafe impl<T> Send for OneThread<T> {}

#[derive(Default)]
struct State {
    ctx: Option<egui::Context>,
    questions: Vec<Question>,
    /// Closed without an answer: no, until NotepadEX starts again.
    later: HashSet<(String, Access, String)>,
    window: bool,
    /// The answers the window shows, and when they were read.
    listed: Option<(Instant, Kept)>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether extension `info` may do what `request` says; the user is asked
/// when there is no answer yet, so this may take long: never call it from
/// the window's thread.
#[cfg(not(target_arch = "wasm32"))]
pub fn ask(info: &ExtensionInfo, request: &Request) -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let tell = move |yes| {
        let _ = tx.send(yes);
    };
    match decide(&info.id, &info.name, request, || Box::new(tell)) {
        Some(answer) => answer,
        None => said(request, rx.recv().unwrap_or(false)),
    }
}

/// The same without waiting: `done` gets the answer.
#[cfg(target_arch = "wasm32")]
pub fn ask_then(
    id: &str,
    name: &str,
    request: &Request,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    let done = std::rc::Rc::new(std::cell::Cell::new(Some(done)));
    let (asked, later) = (request.clone(), done.clone());
    let tell = move |yes| {
        if let Some(done) = later.take() {
            done(said(&asked, yes));
        }
    };
    if let Some(answer) = decide(id, name, request, || OneThread(Box::new(tell))) {
        if let Some(done) = done.take() {
            done(answer);
        }
    }
}

fn said(request: &Request, yes: bool) -> Result<(), String> {
    if yes {
        return Ok(());
    }
    Err(format!(
        "not allowed: {}. Zed Extensions > Extension Permissions changes that",
        one_line(&request.text(), 200)
    ))
}

/// The answer, when there is one already; otherwise the user is asked, and
/// what `waiting` makes hears of it.
fn decide(
    id: &str,
    name: &str,
    request: &Request,
    waiting: impl FnOnce() -> Waiting,
) -> Option<Result<(), String>> {
    // (the tests' extensions are their own)
    if cfg!(test) {
        return Some(Ok(()));
    }
    if let Some(yes) = decision(&read(), id, request) {
        return Some(said(request, yes));
    }
    let mut s = state();
    let key = (id.to_string(), request.access, request.what.clone());
    // no window that could ask
    let Some(ctx) = s.ctx.clone().filter(|_| !s.later.contains(&key)) else {
        return Some(said(request, false));
    };
    match (s.questions.iter_mut()).find(|q| q.id == id && q.request == *request) {
        Some(q) => q.waiting.push(waiting()),
        None => s.questions.push(Question {
            id: id.to_string(),
            name: name.to_string(),
            request: request.clone(),
            waiting: vec![waiting()],
        }),
    }
    ctx.request_repaint();
    None
}

/// Asks before a program is started that extension `info` named.
#[cfg(not(target_arch = "wasm32"))]
pub fn ask_run(
    info: &ExtensionInfo,
    program: &str,
    args: &[String],
    env: &[(String, String)],
    server: Option<&nex_core::ssh::Server>,
) -> Result<(), String> {
    let work = crate::ext_host::work_dir(server, info)?;
    let request = nex_ext_host::permissions::run(&work, program, args, env, server);
    ask(info, &request)
}

/// Every frame: the question and the list.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    {
        let mut s = state();
        if s.ctx.is_none() {
            s.ctx = Some(ctx.clone());
        }
        if s.questions.is_empty() && !s.window {
            return;
        }
    }
    // one question at a time in that corner
    if !app.trust.asks() {
        question(app, ctx);
    }
    window(app, ctx);
}

pub fn open_window() {
    let mut s = state();
    s.window = true;
    s.listed = None;
}

enum Answer {
    Yes,
    No,
    All,
    Later,
}

fn question(app: &mut App, ctx: &egui::Context) {
    let (id, name, request, more) = {
        let s = state();
        let Some(q) = s.questions.first() else {
            return;
        };
        let more = s.questions.len() - 1;
        (q.id.clone(), q.name.clone(), q.request.clone(), more)
    };
    let name = one_line(&name, 60);
    let window = egui::Id::unique("extension_question");
    let mut open = !crate::os_window::escaped(ctx, window);
    let mut answer = None;
    crate::tab_order::by_itself(ctx, window);
    egui::Window::new("Allow this Zed extension?")
        .id(window)
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        // where it takes no click or key meant for the text
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
        .show(ctx, |ui| {
            ui.set_max_width(crate::narrow::width(ui.ctx(), 440.0));
            ui.label(crate::said!("{name} wants to:"));
            ui.add_space(4.0);
            let what = one_line(&request.text(), 300);
            ui.add(egui::Label::new(RichText::new(what).strong()).wrap());
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .id_salt("extension_question_detail")
                .max_height(110.0)
                .show(ui, |ui| {
                    let detail = RichText::new(plain(&request.detail)).monospace().small();
                    ui.add(egui::Label::new(detail).wrap());
                });
            ui.add_space(6.0);
            ui.label(match request.access {
                Access::Download => {
                    "The extension chooses what it downloads, and may use it as a program."
                }
                Access::Send => "What is sent can hold text of your project.",
                Access::Run if crate::platform::IS_WEB => {
                    "The program can read the files of the opened folder, and asks before it sends anything."
                }
                Access::Run => {
                    "A program can read and change your files, like any other on this computer."
                }
            });
            if more > 0 {
                ui.weak(format!("{more} more to answer after this"));
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Allow").clicked() {
                    answer = Some(Answer::Yes);
                }
                if ui.button("Don't Allow").clicked() {
                    answer = Some(Answer::No);
                }
                if ui
                    .button("Allow Everything")
                    .on_hover_text(format!(
                        "{name} may download, send and run what it wants, without asking"
                    ))
                    .clicked()
                {
                    answer = Some(Answer::All);
                }
            });
        });
    let answer = match answer {
        Some(a) => a,
        None if !open => Answer::Later,
        None => return,
    };
    let yes = matches!(answer, Answer::Yes | Answer::All);
    let key = (request.access, request.what.clone());
    if !matches!(answer, Answer::Later) {
        let written = change(|kept| {
            let a = kept.entry(id.clone()).or_default();
            a.name = name.clone();
            if matches!(answer, Answer::All) {
                a.all = true;
            } else {
                a.each.insert(key.clone(), yes);
            }
        });
        if let Err(e) = written {
            app.notify(ctx, format!("{}: {e}", file().display()));
        }
    }
    let mut s = state();
    s.listed = None;
    if matches!(answer, Answer::Later) {
        s.later.insert((id.clone(), key.0, key.1.clone()));
    }
    // the same thing with other details, and all else after "everything"
    let all = matches!(answer, Answer::All);
    let (answered, rest) = (std::mem::take(&mut s.questions).into_iter()).partition(|q| {
        let same = q.request.access == key.0 && q.request.what == key.1;
        q.id == id && (same || all)
    });
    let answered: Vec<Question> = answered;
    s.questions = rest;
    // (they may ask the next thing at once)
    drop(s);
    for w in answered.into_iter().flat_map(|q| q.waiting) {
        #[cfg(target_arch = "wasm32")]
        let w = w.0;
        w(yes);
    }
    if !yes {
        app.notify(
            ctx,
            format!(
                "{name} was not allowed to. Zed Extensions > Extension Permissions changes that"
            ),
        );
    }
    ctx.request_repaint();
}

fn window(app: &mut App, ctx: &egui::Context) {
    /// How often the file is looked at for answers given in other windows.
    const RECHECK: Duration = Duration::from_secs(1);
    let kept = {
        let mut s = state();
        if !s.window {
            return;
        }
        match &s.listed {
            Some((at, kept)) if at.elapsed() < RECHECK => kept.clone(),
            _ => {
                let kept = read();
                s.listed = Some((Instant::now(), kept.clone()));
                kept
            }
        }
    };
    let mut open = true;
    let mut edited = kept.clone();
    crate::os_window::simple(
        ctx,
        "extension-permissions",
        WINDOW_TITLE,
        560.0,
        &mut open,
        |ui| {
            ui.label(if crate::platform::IS_WEB {
                "What Zed extensions may download, send and run in this browser. What is not listed is asked about."
            } else {
                "What Zed extensions may download, send and run on this computer. What is not listed is asked about."
            });
            ui.add_space(8.0);
            if kept.is_empty() {
                ui.weak("Nothing yet. NotepadEX asks when an extension needs something.");
            }
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (id, a) in &kept {
                        let name = one_line(&a.name, 60);
                        let Some(e) = edited.get_mut(id) else {
                            continue;
                        };
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&name).strong());
                            let tick = ui
                                .checkbox(&mut e.all, "Allow everything")
                                .on_hover_text("Except what is not allowed below");
                            crate::a11y::rename(&tick, &crate::said!("Allow everything: {name}"));
                        });
                        for ((access, what), yes) in &a.each {
                            let key = (*access, what.clone());
                            let shown = one_line(&text(*access, what), 300);
                            ui.horizontal(|ui| {
                                ui.add_space(12.0);
                                let remove = ui.button("Remove").on_hover_text("Ask again");
                                crate::a11y::rename(
                                    &remove,
                                    &crate::said!("Remove: {name}: {shown}"),
                                );
                                let mut on = *yes;
                                let label = if on { "Allowed" } else { "Not allowed" };
                                let tick = ui.checkbox(&mut on, label);
                                crate::a11y::rename(&tick, &format!("{label}: {name}: {shown}"));
                                ui.add(egui::Label::new(&shown).truncate())
                                    .on_hover_text(&shown);
                                if remove.clicked() {
                                    e.each.remove(&key);
                                } else if on != *yes {
                                    e.each.insert(key, on);
                                }
                            });
                        }
                        ui.add_space(6.0);
                    }
                });
        },
    );
    state().window = open;
    if edited == kept {
        return;
    }
    edited.retain(|_, a| a.all || !a.each.is_empty());
    // only what changed here, over what other windows wrote meanwhile
    let written = change(|now| {
        for id in kept.keys() {
            if kept.get(id) != edited.get(id) {
                match edited.get(id) {
                    Some(a) => now.insert(id.clone(), a.clone()),
                    None => now.remove(id),
                };
            }
        }
    });
    if let Err(e) = written {
        app.notify(ctx, format!("{}: {e}", file().display()));
    }
    {
        let mut s = state();
        s.listed = None;
        // what was put off is asked again
        s.later.clear();
    }
    // the language servers of extensions start, or stop, by the new answers
    crate::lsp::reload_config(app, ctx);
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(access: Access, what: &str) -> Request {
        Request {
            access,
            what: what.into(),
            detail: String::new(),
        }
    }

    #[test]
    fn answers_are_kept_and_cover_what_was_asked() {
        let mut kept = Kept::new();
        let a = kept.entry("go".into()).or_default();
        a.name = "Go".into();
        a.each
            .insert((Access::Download, "github.com/golang/tools".into()), true);
        a.each.insert((Access::Run, "/bin/sh".into()), false);
        assert_eq!(parse(&to_text(&kept)), kept);
        let ask = |k: &Kept, access, what| decision(k, "go", &request(access, what));
        assert_eq!(
            ask(&kept, Access::Download, "github.com/golang/tools"),
            Some(true)
        );
        // downloading from a site is not sending to it
        assert_eq!(ask(&kept, Access::Send, "github.com/golang/tools"), None);
        assert_eq!(ask(&kept, Access::Run, "/bin/sh"), Some(false));
        assert_eq!(ask(&kept, Access::Run, "/usr/bin/go"), None);
        kept.get_mut("go").unwrap().all = true;
        assert_eq!(ask(&kept, Access::Run, "/usr/bin/go"), Some(true));
        // a "no" stays one
        assert_eq!(ask(&kept, Access::Run, "/bin/sh"), Some(false));
        assert_eq!(
            decision(&kept, "other", &request(Access::Run, "/bin/sh")),
            None
        );
    }

    #[test]
    fn a_damaged_file_allows_nothing() {
        assert!(parse("{ \"extensions\": ").is_empty());
        assert!(parse("[]").is_empty());
        let kept = parse(r#"{"extensions": {"x": {"everything": "yes", "run": {"a": 1}}}}"#);
        assert_eq!(decision(&kept, "x", &request(Access::Run, "a")), None);
    }

    #[test]
    fn a_question_shows_what_is_there() {
        assert_eq!(one_line("a\nb", 10), "a b");
        assert_eq!(one_line("abc\u{202e}def", 4), "abc\u{fffd}…");
    }
}
