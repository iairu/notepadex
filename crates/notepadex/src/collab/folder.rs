//! The folder that is shared, in the app of the person who shares: files
//! the others ask for are opened here in tabs behind the current one, saved
//! here when they save them, and made, renamed and deleted for them.
//!
//! In the web app a file arrives a moment after it was asked for, and what
//! is deleted is gone: there is no recycle bin. So it waits for the first,
//! and asks the user about the second.

use super::{share_doc, shared_id, stop_sharing, unshareable, Open};
use crate::app::App;
use crate::opening::{self, What, Why};
use nex_collab::wire::{Answer, Ask, DocId, PersonId, Query};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// The most files the others can have open at once.
const MAX_OPEN: usize = 200;

/// A save somebody waits for.
struct Saving {
    who: PersonId,
    ask: u32,
    doc: DocId,
}

#[derive(Default)]
pub struct Host {
    /// Who has the files of the folder open.
    holders: BTreeMap<DocId, BTreeSet<PersonId>>,
    /// Opened for others only: closed again when nobody has them open.
    behind: BTreeSet<DocId>,
    /// Asked for: what was typed just before is in the documents only
    /// after this frame's sync.
    to_save: Vec<Saving>,
    to_search: Vec<(PersonId, u32, Query)>,
    /// Begun.
    saving: Vec<Saving>,
    /// The tab just made for somebody.
    new: Option<u64>,
    /// The files with passwords or keys that may be shared or not, as the
    /// user said.
    answers: HashMap<PathBuf, bool>,
    /// The user is asked about these.
    asking: BTreeSet<PathBuf>,
    /// Whether the file in front has some: its tab, and which revision.
    front: Option<(u64, u64, bool)>,
    /// Asked for, and still on the way from the browser.
    #[cfg(target_arch = "wasm32")]
    coming: Vec<(PersonId, u32, String)>,
    /// Who wants to delete what.
    #[cfg(target_arch = "wasm32")]
    deleting: std::collections::VecDeque<(PersonId, u32, String)>,
}

/// Its real name, as the tabs have it.
fn real(dir: &Path) -> PathBuf {
    nex_core::wsl::normalize(&crate::drives::real(dir))
}

/// Shares `dir` with the session that is there.
pub fn share(app: &mut App, ctx: &egui::Context, dir: &Path) {
    let Some(session) = &mut app.collab.session else {
        return;
    };
    match session.share_folder(&real(dir)) {
        Ok(()) => {
            let name = session.folder().map(|f| f.name.clone()).unwrap_or_default();
            app.notify(ctx, format!("The folder \"{name}\" is shared"));
        }
        Err(e) => {
            app.collab.problem = format!("The folder cannot be shared: {e}");
            app.collab.window = true;
        }
    }
}

/// Stops sharing the folder, and the files that were shared with it.
pub fn unshare(app: &mut App) {
    let Some(session) = &mut app.collab.session else {
        return;
    };
    session.unshare_folder();
    let quiet: Vec<DocId> = session
        .docs
        .keys()
        .copied()
        .filter(|id| session.is_quiet(*id))
        .collect();
    close_behind(app);
    for id in quiet {
        stop_sharing(app, id);
    }
    app.collab.host = Host::default();
}

/// Tab `index` is this file.
fn is_at(app: &App, index: usize, path: &Path) -> bool {
    app.tabs[index]
        .doc
        .path
        .as_deref()
        .is_some_and(|p| p == path || real(p) == path)
}

fn answer(app: &App, who: PersonId, ask: u32, a: Answer) {
    if let Some(s) = &app.collab.session {
        s.answer(who, ask, a);
    }
}

fn fail(app: &App, who: PersonId, ask: u32, why: &str) {
    answer(app, who, ask, Answer::Failed(why.into()));
}

/// Somebody asks for something in the folder.
pub fn asked(app: &mut App, ctx: &egui::Context, who: PersonId, n: u32, ask: Ask) {
    let Some(session) = &mut app.collab.session else {
        return;
    };
    match ask {
        Ask::Open(rel) => open(app, who, n, rel),
        Ask::Close(id) => {
            if let Some(h) = app.collab.host.holders.get_mut(&id) {
                h.remove(&who);
            }
        }
        Ask::Save(doc) => app.collab.host.to_save.push(Saving { who, ask: n, doc }),
        Ask::Search(q) => app.collab.host.to_search.push((who, n, q)),
        Ask::StopSearch => session.stop_search(who),
        #[cfg(target_arch = "wasm32")]
        Ask::Delete(rel) => ask_to_delete(app, who, n, rel),
        #[cfg(not(target_arch = "wasm32"))]
        Ask::Delete(_) => change(app, ctx, who, n, ask),
        Ask::NewFile(_) | Ask::NewFolder(_) | Ask::Rename(..) => change(app, ctx, who, n, ask),
    }
}

/// What came of a change on the disk.
enum Changed {
    Made,
    Moved(PathBuf, PathBuf),
    Gone,
}

/// Whether `rel` is `path`, or in that folder.
fn within(rel: &str, path: &str) -> bool {
    rel.strip_prefix(path)
        .is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

#[cfg(not(target_arch = "wasm32"))]
fn remove(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn remove(path: &Path) -> Result<(), String> {
    nex_core::fs::remove(path).map_err(|e| e.to_string())
}

/// Somebody wants to delete something: the user is asked.
#[cfg(target_arch = "wasm32")]
fn ask_to_delete(app: &mut App, who: PersonId, n: u32, rel: String) {
    let folder = app.collab.session.as_ref().and_then(|s| s.folder());
    let Some(folder) = folder else {
        return fail(app, who, n, "No folder is shared any more.");
    };
    if let Err(why) = folder.files().may_delete(&rel) {
        return fail(app, who, n, &why);
    }
    let waiting = &mut app.collab.host.deleting;
    if waiting.len() >= 20 {
        return fail(app, who, n, "Too much is waiting to be deleted already.");
    }
    waiting.push_back((who, n, rel));
}

/// Asks whether the others may delete what they want to.
#[cfg(target_arch = "wasm32")]
pub fn deletions(app: &mut App, ctx: &egui::Context) {
    let Some((who, n, rel)) = app.collab.host.deleting.front().cloned() else {
        return;
    };
    let people = app.collab.session.as_ref().map(|s| &s.people);
    let Some(person) = people.and_then(|p| p.get(&who)) else {
        app.collab.host.deleting.pop_front();
        return;
    };
    let name = person.info.name.clone();
    let mut answer = None;
    egui::Window::new("Delete for Good?")
        .id(egui::Id::unique("nex_collab_delete").with((who, n)))
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 80.0))
        .show(ctx, |ui| {
            ui.set_width(crate::narrow::width(ui.ctx(), 380.0));
            let asks = format!("\"{name}\" wants to delete \"{rel}\" in the folder you share.");
            ui.add(egui::Label::new(egui::RichText::new(asks).strong()).wrap());
            let gone = "Browsers have no recycle bin: it cannot be brought back.";
            ui.add(egui::Label::new(gone).wrap());
            ui.horizontal(|ui| {
                if ui.button("Keep").clicked() {
                    answer = Some(false);
                }
                if ui.button("Delete").clicked() {
                    answer = Some(true);
                }
            });
        });
    let Some(yes) = answer else {
        return;
    };
    app.collab.host.deleting.pop_front();
    if yes {
        change(app, ctx, who, n, Ask::Delete(rel));
    } else {
        fail(app, who, n, "The person who shares the folder keeps it.");
    }
    ctx.request_repaint();
}

/// Makes, renames or deletes a file or folder for somebody.
fn change(app: &mut App, ctx: &egui::Context, who: PersonId, n: u32, ask: Ask) {
    if crate::cmdline::saving_forbidden(app) {
        return fail(app, who, n, "Saving is turned off there.");
    }
    let Some((session, folder)) = app
        .collab
        .session
        .as_ref()
        .and_then(|s| Some((s, s.folder()?)))
    else {
        return fail(app, who, n, "No folder is shared any more.");
    };
    let name = session.people.get(&who).map(|p| p.info.name.clone());
    let name = name.unwrap_or_else(|| crate::native_lang::ui("Somebody").into_owned());
    let (files, root) = (folder.files(), folder.root.clone());
    if let Ask::Delete(rel) = &ask {
        // nobody's work goes with it
        let path = root.join(rel);
        let unsaved = app.tabs.iter().any(|t| {
            let p = t.doc.path.as_ref();
            t.doc.is_dirty() && p.is_some_and(|p| p.starts_with(&path))
        });
        if unsaved {
            let why = "There are changes that are not saved. Save them first.";
            return fail(app, who, n, why);
        }
    }
    // what is being saved is there before it moves
    #[cfg(not(target_arch = "wasm32"))]
    crate::saving::wait_all(app);
    let (job, ctx) = (ask.clone(), ctx.clone());
    opening::aside(
        app,
        move || match &job {
            Ask::NewFile(rel) => files.create(rel, false).map(|_| Changed::Made),
            Ask::NewFolder(rel) => files.create(rel, true).map(|_| Changed::Made),
            Ask::Rename(from, to) => files.rename(from, to).map(|(a, b)| Changed::Moved(a, b)),
            Ask::Delete(rel) => files.delete(rel, remove).map(|_| Changed::Gone),
            _ => Err("This cannot be done.".into()),
        },
        move |app, done| {
            match done {
                Err(why) => return fail(app, who, n, &why),
                Ok(Changed::Moved(from, to)) => follow(app, &ask, &from, &to),
                Ok(Changed::Gone) => forget(app, &ask),
                Ok(Changed::Made) => {}
            }
            app.panels.watch.invalidate();
            answer(app, who, n, Answer::Done);
            let what = match &ask {
                Ask::Rename(from, to) => crate::said!("{name} renamed \"{from}\" to \"{to}\""),
                Ask::Delete(rel) => format!("{name} deleted \"{rel}\""),
                Ask::NewFolder(rel) => format!("{name} made the folder \"{rel}\""),
                Ask::NewFile(rel) => format!("{name} made the file \"{rel}\""),
                _ => return,
            };
            app.notify(&ctx, what);
        },
    );
}

/// The shared documents in the folder at `path`.
fn docs_in(app: &App, path: &str) -> Vec<(DocId, String)> {
    let Some(s) = &app.collab.session else {
        return Vec::new();
    };
    s.located()
        .filter(|(_, rel)| within(rel, path))
        .map(|(id, rel)| (id, rel.to_string()))
        .collect()
}

/// Files were renamed for somebody: those that are open go along, here and
/// at the others'.
fn follow(app: &mut App, ask: &Ask, old: &Path, new: &Path) {
    let Ask::Rename(from, to) = ask else {
        return;
    };
    crate::folder_ops::follow(app, old, new);
    for (id, rel) in docs_in(app, from) {
        if let Some(s) = &mut app.collab.session {
            s.relocate(id, format!("{to}{}", &rel[from.len()..]));
        }
    }
}

/// Files were deleted for somebody: they are no longer shared, and tabs
/// that were opened for others only close.
fn forget(app: &mut App, ask: &Ask) {
    let Ask::Delete(path) = ask else {
        return;
    };
    for (id, _) in docs_in(app, path) {
        app.collab.host.holders.remove(&id);
        if app.collab.host.behind.contains(&id) {
            close_one(app, id);
        }
        stop_sharing(app, id);
    }
}

fn search(app: &mut App, who: PersonId, n: u32, q: Query) {
    let Some(session) = &mut app.collab.session else {
        return;
    };
    // what is not saved yet is searched as it is
    let mut open = HashMap::new();
    if let Some(f) = session.folder() {
        for t in app.tabs.iter().filter(|t| t.doc.is_dirty()) {
            if t.doc.is_outside() || t.doc.is_encrypted() {
                continue;
            }
            if let Some(rel) = t.doc.path.as_ref().and_then(|p| f.name_of(p)) {
                open.insert(rel, t.doc.text());
            }
        }
    }
    session.search(who, n, &q, open);
}

/// The document is open for somebody.
fn hold(app: &mut App, who: PersonId, n: u32, id: DocId) {
    app.collab.host.holders.entry(id).or_default().insert(who);
    answer(app, who, n, Answer::Opened(id));
}

fn open(app: &mut App, who: PersonId, n: u32, rel: String) {
    let Some(session) = &app.collab.session else {
        return;
    };
    if let Some(id) = session.at_path(&rel) {
        return hold(app, who, n, id);
    }
    let Some(folder) = session.folder() else {
        return fail(app, who, n, "No folder is shared any more.");
    };
    if app.collab.host.holders.len() >= MAX_OPEN {
        return fail(app, who, n, "Too many files are open already.");
    }
    let files = folder.files();
    #[cfg(target_arch = "wasm32")]
    if files.is_loading(&rel) {
        let coming = &mut app.collab.host.coming;
        if coming.len() >= MAX_OPEN {
            return fail(app, who, n, "Too many files are open already.");
        }
        return coming.push((who, n, rel));
    }
    let name = rel.clone();
    let answers = app.collab.host.answers.clone();
    // the disk may be slow: the window does not wait for it
    opening::aside(
        app,
        move || {
            let path = files.find_text(&name)?;
            let found = match answers.get(&path) {
                Some(true) => Vec::new(),
                _ => secrets_in(&path)?,
            };
            Ok((path, found))
        },
        move |app, found: Result<_, String>| match found {
            Err(why) => fail(app, who, n, &why),
            Ok((path, mut found)) => {
                let cleared = app.collab.host.answers.get(&path) == Some(&true);
                let tab = app.tabs.iter().find(|t| t.doc.path.as_ref() == Some(&path));
                if let Some(t) = tab.filter(|_| !cleared) {
                    // as it is now, not as it was saved
                    found = crate::leaks::describe(&t.doc.text());
                }
                if !found.is_empty() {
                    let why = ask_about(app, path, found);
                    return fail(app, who, n, why);
                }
                if app.tabs.iter().any(|t| t.doc.path.as_ref() == Some(&path)) {
                    return give(app, who, n, rel, &path);
                }
                // (nothing but its text: no session, workspace or
                // database opens because somebody else asked)
                let at = path.clone();
                opening::read_then(app, &path, Why::Session, move |app, read| {
                    if !app.tabs.iter().any(|t| t.doc.path.as_ref() == Some(&at)) {
                        if let Err(why) = open_behind(app, &at, read) {
                            return fail(app, who, n, why);
                        }
                    }
                    give(app, who, n, rel, &at);
                });
            }
        },
    );
}

/// The passwords and keys in a file, for the question about them.
fn secrets_in(path: &Path) -> Result<Vec<String>, String> {
    let bytes = nex_core::fs::read(path).map_err(|_| "The file cannot be read.")?;
    let text = String::from_utf8(bytes)
        .unwrap_or_else(|e| nex_core::Document::from_bytes(e.as_bytes()).text());
    Ok(crate::leaks::describe(&text))
}

/// Somebody wants a file with passwords or keys: the user is asked, once.
/// What to tell the others meanwhile.
fn ask_about(app: &mut App, path: PathBuf, found: Vec<String>) -> &'static str {
    let host = &mut app.collab.host;
    if host.answers.get(&path) == Some(&false) {
        return "This file is not shared: it seems to hold a password or key.";
    }
    if host.asking.insert(path.clone()) {
        let name = path.file_name().unwrap_or(path.as_os_str());
        let name = name.to_string_lossy().into_owned();
        let act = crate::leaks::Act::Collab(super::Waiting::File(path));
        crate::leaks::ask(app, name, found, act);
    }
    "This file seems to hold a password or key. The person who shares it is being asked: try again in a moment."
}

/// The user's answer.
pub fn allowed(app: &mut App, ctx: &egui::Context, path: PathBuf, yes: bool) {
    let host = &mut app.collab.host;
    host.asking.remove(&path);
    host.front = None;
    if yes {
        let name = path.file_name().unwrap_or(path.as_os_str());
        let text = format!("The others can open \"{}\" now", name.to_string_lossy());
        app.notify(ctx, text);
    }
    app.collab.host.answers.insert(path, yes);
}

/// Whether the file in front, tab `index`, can be shared without asking.
/// (Nobody asked for it: when it has passwords or keys, it is not.)
fn front_is_clean(app: &mut App, index: usize) -> bool {
    let tab = &app.tabs[index];
    let allowed = |p: &PathBuf| app.collab.host.answers.get(p) == Some(&true);
    if tab.doc.path.as_ref().is_some_and(allowed) {
        return true;
    }
    let now = (tab.id, tab.doc.revision());
    if let Some((id, revision, clean)) = app.collab.host.front {
        if (id, revision) == now {
            return clean;
        }
    }
    let clean = !nex_core::leaks::any(&tab.doc.text());
    app.collab.host.front = Some((now.0, now.1, clean));
    clean
}

/// Opens a file that was read in a tab behind the current one.
fn open_behind(app: &mut App, path: &Path, mut read: opening::Read) -> Result<(), &'static str> {
    // the session may have ended meanwhile
    if app.collab.session.is_none() {
        return Err("The session is over.");
    }
    read.learn(app);
    let doc = match read.what {
        What::Text(Ok(doc)) | What::Notebook(Ok(doc)) => doc,
        What::Locked(_) => return Err("A password-protected document is not shared."),
        What::Text(Err(_)) | What::Notebook(Err(_)) => return Err("The file cannot be read."),
        _ => return Err("Only text can be shared."),
    };
    let front = app.tabs[app.active.min(app.tabs.len() - 1)].id;
    app.push_tab(doc, String::new());
    let id = app.tabs[app.active].id;
    if let Some(stamp) = read.stamp {
        app.watch.known_as(id, path.to_path_buf(), stamp);
    }
    opening::go_back(app, front);
    app.collab.host.new = Some(id);
    Ok(())
}

/// Shares the open file `path` and says so to the one who asked.
fn give(app: &mut App, who: PersonId, n: u32, rel: String, path: &Path) {
    let new = app.collab.host.new.take();
    let Some(i) = app
        .tabs
        .iter()
        .position(|t| t.doc.path.as_deref() == Some(path))
    else {
        return fail(app, who, n, "The file cannot be read.");
    };
    if let Some(id) = shared_id(app, i) {
        if let Some(s) = &mut app.collab.session {
            if s.path(id).is_none() {
                s.locate(id, rel);
            }
        }
        return hold(app, who, n, id);
    }
    let why = unshareable(app, i);
    let shared = if why.is_empty() {
        share_doc(app, i, Some(rel))
    } else {
        None
    };
    match shared {
        Some(id) => {
            if new == Some(app.tabs[i].id) {
                app.collab.host.behind.insert(id);
            }
            hold(app, who, n, id);
        }
        None => {
            if new == Some(app.tabs[i].id) {
                remove_tab(app, app.tabs[i].id);
            }
            fail(app, who, n, why);
        }
    }
}

fn save(app: &mut App, who: PersonId, n: u32, id: DocId) {
    let Some(session) = &app.collab.session else {
        return;
    };
    let tab = app.collab.open.get(&id).map(|o| o.tab);
    let place = session.path(id).zip(session.folder());
    let index = app.tabs.iter().position(|t| Some(t.id) == tab);
    let (Some((rel, folder)), Some(index)) = (place, index) else {
        return fail(app, who, n, "This document is in no shared folder.");
    };
    let index = crate::views::document_index(app, index);
    // (it may have got another file here with Save As)
    if !is_at(app, index, &folder.root.join(rel)) {
        return fail(app, who, n, "This document is in no shared folder.");
    }
    if crate::cmdline::saving_forbidden(app) {
        return fail(app, who, n, "Saving is turned off there.");
    }
    if !app.tabs[index].doc.is_dirty() {
        return answer(app, who, n, Answer::Saved(id));
    }
    app.collab.host.saving.push(Saving {
        who,
        ask: n,
        doc: id,
    });
    app.save_in_background(index, false);
}

/// Tab `index` was written to its file.
pub fn saved(app: &mut App, index: usize) {
    if app.collab.host.saving.is_empty() {
        return;
    }
    let Some(id) = shared_id(app, index) else {
        return;
    };
    let done: Vec<Saving> = app
        .collab
        .host
        .saving
        .extract_if(.., |s| s.doc == id)
        .collect();
    for s in done {
        answer(app, s.who, s.ask, Answer::Saved(id));
    }
}

/// Once a frame, after the shared texts were brought together.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(target_arch = "wasm32")]
    {
        for (who, n, rel) in std::mem::take(&mut app.collab.host.coming) {
            open(app, who, n, rel);
        }
        deletions(app, ctx);
        // the browser tells of no changes: it is asked now and then
        let shared = app.collab.session.as_ref();
        if shared.is_some_and(|s| s.folder().is_some() && !s.people.is_empty()) {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = ctx;
    for s in std::mem::take(&mut app.collab.host.to_save) {
        save(app, s.who, s.ask, s.doc);
    }
    for (who, n, q) in std::mem::take(&mut app.collab.host.to_search) {
        search(app, who, n, q);
    }
    let Some(session) = &app.collab.session else {
        return;
    };
    let Some(folder) = session.folder() else {
        return;
    };
    let host = &mut app.collab.host;
    // who left has nothing open
    for h in host.holders.values_mut() {
        h.retain(|p| session.people.contains_key(p));
    }
    host.holders
        .retain(|id, h| !h.is_empty() && session.docs.contains_key(id));

    // the file in front here is shared too, so that the others can follow
    let active = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    let rel = app.tabs[active]
        .doc
        .path
        .as_ref()
        .and_then(|p| folder.name_of(p));
    if let Some(rel) = rel {
        match shared_id(app, active) {
            Some(id) => {
                let unknown = session.path(id).is_none();
                app.collab.host.behind.remove(&id);
                if let Some(s) = app.collab.session.as_mut().filter(|_| unknown) {
                    s.locate(id, rel);
                }
            }
            None if unshareable(app, active).is_empty() && front_is_clean(app, active) => {
                share_doc(app, active, Some(rel));
            }
            None => {}
        }
    }
    moved(app);
    unsaved(app);
    let idle: Vec<DocId> = app
        .collab
        .host
        .behind
        .iter()
        .filter(|id| !app.collab.host.holders.contains_key(id))
        .copied()
        .collect();
    for id in idle {
        close_one(app, id);
    }
}

/// A file that was saved under another name here is no file of the folder
/// any more.
fn moved(app: &mut App) {
    let Some(session) = &app.collab.session else {
        return;
    };
    let Some(root) = session.folder().map(|f| f.root.clone()) else {
        return;
    };
    let gone: Vec<DocId> = app
        .collab
        .open
        .iter()
        .filter(|(id, o)| {
            let Some(rel) = session.path(**id).filter(|_| session.is_quiet(**id)) else {
                return false;
            };
            let tab = app.tabs.iter().position(|t| t.id == o.tab);
            tab.is_some_and(|t| {
                let t = crate::views::document_index(app, t);
                app.tabs[t].doc.path.as_deref() != Some(root.join(rel).as_path())
                    && !is_at(app, t, &root.join(rel))
            })
        })
        .map(|(id, _)| *id)
        .collect();
    for id in gone {
        stop_sharing(app, id);
    }
}

/// Saves that ended without [`saved`] went wrong.
fn unsaved(app: &mut App) {
    if app.collab.host.saving.is_empty() {
        return;
    }
    let waiting = std::mem::take(&mut app.collab.host.saving);
    for s in waiting {
        let tab = app.collab.open.get(&s.doc).map(|o| o.tab);
        let index = app.tabs.iter().position(|t| Some(t.id) == tab);
        if index.is_some_and(|i| crate::saving::of_tab(app, i)) {
            app.collab.host.saving.push(s);
        } else {
            fail(app, s.who, s.ask, "The file could not be saved.");
        }
    }
}

/// Closes a file that was opened for others only, unless there is
/// something in it to save.
fn close_one(app: &mut App, id: DocId) {
    let Some(&Open { tab, .. }) = app.collab.open.get(&id) else {
        app.collab.host.behind.remove(&id);
        return;
    };
    let Some(i) = app.tabs.iter().position(|t| t.id == tab) else {
        return;
    };
    if app.tabs[i].doc.is_dirty() || i == app.active || crate::saving::of_tab(app, i) {
        return;
    }
    app.collab.host.behind.remove(&id);
    stop_sharing(app, id);
    remove_tab(app, tab);
}

/// The same for all of them: the session is over.
pub fn close_behind(app: &mut App) {
    for id in app.collab.host.behind.clone() {
        close_one(app, id);
    }
}

/// Removes a tab behind the current one, whose view stays as it is.
fn remove_tab(app: &mut App, id: u64) {
    let keep = |app: &App| {
        let v = &app.tabs[app.active.min(app.tabs.len() - 1)].view;
        (v.focus, v.reveal_caret)
    };
    let (focus, reveal) = keep(app);
    app.remove_tab(id);
    let active = app.active;
    let v = &mut app.tabs[active].view;
    (v.focus, v.reveal_caret) = (focus, reveal);
}
