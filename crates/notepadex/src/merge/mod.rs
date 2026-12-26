//! Beyond Notepad++: a three-way merge editor, as VS Code, KDiff3 and Meld
//! have one. Above, side by side with their lines aligned, are the current
//! text, the base both sides started from and the incoming text; below is
//! the result, an ordinary document in the ordinary editor.
//!
//! What only one side changed is taken as it is. A conflict stands in the
//! result between git's markers until a side is ticked above it (both can
//! be, in the order they are ticked), the words both sides changed are
//! combined, or it is edited by hand; undo works for all of it. Complete
//! Merge saves the result and, for a file of a git merge, marks it as
//! resolved.
//!
//! It opens from the Git Panel (Merge, beside a file with conflicts), from
//! View > Git > Open in Merge Editor, View > Compare > Three-Way Merge… and
//! the command line: `--merge ours theirs base result`. With `--wait`
//! NotepadEX runs in a window of its own until the merge is complete and
//! its exit code says whether it was, which is what `git mergetool` needs;
//! View > Git > Use NotepadEX as Git's Merge Tool… sets git up for it.
#![cfg_attr(target_arch = "wasm32", allow(dead_code, unused_variables))]

pub mod diff3;
pub mod model;
mod setup;

use crate::app::App;
use diff3::Who;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, Ui};
use model::{Choice, Model, Row, BASE, OURS, THEIRS};
use nex_core::Document;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// View > Git > Open in Merge Editor.
pub const CMD_MERGE_EDITOR: i32 = 937_400;
/// View > Compare > Three-Way Merge….
pub const CMD_MERGE_FILES: i32 = 937_401;
/// View > Git > Use NotepadEX as Git's Merge Tool….
pub const CMD_MERGE_SETUP: i32 = 937_402;
pub const CMD_NEXT: i32 = 937_403;
pub const CMD_PREV: i32 = 937_404;
const CMD_COMPLETE: i32 = 937_405;

pub fn handles(id: i32) -> bool {
    (CMD_MERGE_EDITOR..=CMD_COMPLETE).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("Next Conflict", CMD_NEXT),
        ("Previous Conflict", CMD_PREV),
        ("Complete Merge", CMD_COMPLETE),
    ]
    .into_iter()
    .map(|(t, id)| (format!("Merge: {t}"), id))
}

/// A merge shown above a tab's editor.
pub struct Merge {
    pub model: Model,
    /// The repository to mark the file as resolved in, and its path there.
    git: Option<(PathBuf, String)>,
    /// The part gone to last.
    current: Option<usize>,
    scroll_to: Option<usize>,
    /// Horizontal scroll, in points.
    h_off: f32,
    /// How much of the height the columns take.
    share: f32,
    show_base: bool,
}

/// The files of a merge; an empty base or result is none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Files {
    pub ours: PathBuf,
    pub theirs: PathBuf,
    pub base: PathBuf,
    pub result: PathBuf,
}

/// The versions of a file with conflicts, once git answered.
struct Found {
    root: PathBuf,
    rel: String,
    path: PathBuf,
    versions: Result<[Vec<u8>; 3], String>,
}

#[derive(Default)]
pub struct State {
    /// The merges by tab id.
    open: HashMap<u64, Merge>,
    /// The Three-Way Merge window: the four paths as typed.
    form: Option<[String; 4]>,
    setup: Option<setup::Setup>,
    channel: Option<std::sync::mpsc::Receiver<Found>>,
    /// `--wait`: the window is there for git (or another program) that
    /// waits for it, and closes with its merge.
    pub waited_for: bool,
    /// The tab of the merge waited for.
    waited_tab: Option<u64>,
    /// Why the command line's merge did not open, told once the window
    /// is there: a message before it would be behind it.
    failed: Option<String>,
}

/// What the process answers with `--wait`: 0, or 1 for a merge that was
/// not completed.
static EXIT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

pub fn exit_code() -> i32 {
    EXIT.load(std::sync::atomic::Ordering::Relaxed)
}

fn set_exit(code: i32) {
    EXIT.store(code, std::sync::atomic::Ordering::Relaxed);
}

// ---- opening ----------------------------------------------------------------

/// Puts a merge above tab `index`, whose document gets the result.
fn start(
    app: &mut App,
    index: usize,
    names: [String; 3],
    docs: [Document; 3],
    git: Option<(PathBuf, String)>,
) {
    let di = crate::views::document_index(app, index);
    let mut model = Model::new(names, docs);
    model.adopt(&mut app.tabs[di].doc);
    let first = (0..model.parts.len())
        .find(|&p| model.choice(p) == Choice::Open)
        .or((!model.parts.is_empty()).then_some(0));
    let id = app.tabs[index].id;
    // a comparison would be in its place
    app.compares.remove(&id);
    app.merge.open.insert(
        id,
        Merge {
            model,
            git,
            current: None,
            scroll_to: None,
            h_off: 0.0,
            share: 0.5,
            show_base: true,
        },
    );
    if let Some(p) = first {
        go_to(app, index, p);
    }
}

/// `--merge` and View > Compare > Three-Way Merge…
pub fn open_files(app: &mut App, files: &Files) -> Result<(), String> {
    let all = [&files.ours, &files.theirs, &files.base, &files.result];
    for path in all.into_iter().filter(|p| !p.as_os_str().is_empty()) {
        crate::drives::check(path)?;
    }
    let read = |p: &Path| Document::load(p).map_err(|e| format!("{}: {e}", p.display()));
    let ours = read(&files.ours)?;
    let theirs = read(&files.theirs)?;
    // git names a base that is not there when both sides added the file
    let base = if files.base.as_os_str().is_empty() || !files.base.exists() {
        Document::new()
    } else {
        read(&files.base)?
    };
    if files.result.is_file() {
        // an open document with changes not saved is used as it is
        crate::opening::open_now(app, &files.result);
    } else {
        app.new_document();
        let doc = &mut app.tab().doc;
        doc.encoding = ours.encoding;
        doc.eol = ours.eol;
        if !files.result.as_os_str().is_empty() {
            doc.path = Some(files.result.clone());
        } else {
            // its language: the extension of the text merged
            let id = app.tab().id;
            let l = nex_core::lang::detect(&files.ours);
            app.lsp.chosen.insert(id, l);
        }
    }
    let name = |p: &Path, what: &str| {
        let n = p.file_name().unwrap_or_default().to_string_lossy();
        format!("{what} ({n})")
    };
    let mut names = [
        name(&files.ours, "Current"),
        "Base".to_string(),
        name(&files.theirs, "Incoming"),
    ];
    let index = app.active;
    from_markers(&app.tabs[index].doc, &mut names);
    start(app, index, names, [ours, base, theirs], None);
    Ok(())
}

/// Merges the unsaved text of tab `index` with what another program put in
/// its file. Without the text both began from (`base`), whatever differs is
/// a conflict.
pub fn open_changed(app: &mut App, index: usize, base: Option<&str>, theirs: Document) {
    let di = crate::views::document_index(app, index);
    let ours = crate::compare::doc_of(&app.tabs[di].doc.text());
    let base = base.map_or_else(Document::new, crate::compare::doc_of);
    let names = ["Your text", "Before", "File on disk"].map(String::from);
    start(app, index, names, [ours, base, theirs], None);
    // whatever the result is, it is not in the file yet
    app.tabs[di].doc.mark_dirty();
}

/// The names git gave the sides in the markers it left: "HEAD" and the
/// branch say more than git's temporary files.
fn from_markers(doc: &Document, names: &mut [String; 3]) {
    let text = doc.text();
    if let Some(c) = crate::git::conflicts::find(text.split('\n')).first() {
        if !c.ours.is_empty() {
            names[OURS] = c.ours.clone();
        }
        if !c.theirs.is_empty() {
            names[THEIRS] = c.theirs.clone();
        }
    }
}

/// Opens a file git could not merge, once git gave its three versions.
pub fn open_conflict(app: &mut App, ctx: &egui::Context, root: &Path, path: &Path) {
    let Some(rel) = crate::git::relative(root, path) else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        app.merge.channel = Some(rx);
        let (root, path, ctx) = (root.to_path_buf(), path.to_path_buf(), ctx.clone());
        std::thread::spawn(move || {
            let versions = crate::git::conflict_versions(&root, &rel);
            let _ = tx.send(Found {
                root,
                rel,
                path,
                versions,
            });
            ctx.request_repaint();
        });
    }
}

fn opened(app: &mut App, ctx: &egui::Context, found: Found) {
    let versions = match found.versions {
        Ok(v) => v,
        Err(e) => {
            app.notify(ctx, e);
            return;
        }
    };
    app.open_path_then(&found.path, move |app| {
        let index = app.active;
        let mut names = ["Current", "Base", "Incoming"].map(String::from);
        from_markers(&app.tabs[index].doc, &mut names);
        let docs = versions.map(|v| Document::from_bytes(&v));
        start(app, index, names, docs, Some((found.root, found.rel)));
    });
}

/// The command line's `--wait` and `--merge`.
pub fn startup(app: &mut App, wait: bool, files: Option<&Files>) {
    app.merge.waited_for = wait;
    let Some(files) = files else {
        return;
    };
    if wait {
        set_exit(1);
    }
    match open_files(app, files) {
        Ok(()) if wait => app.merge.waited_tab = Some(app.tab().id),
        Ok(()) => {}
        Err(e) => app.merge.failed = Some(e),
    }
}

// ---- commands ----------------------------------------------------------------

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if crate::platform::IS_WEB {
        app.notify(ctx, "Merging files needs the desktop app");
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    match id {
        CMD_MERGE_EDITOR => {
            let di = crate::views::document_index(app, index);
            let path = app.tabs[di].doc.path.clone();
            let root = path
                .as_deref()
                .and_then(|p| app.git.root_of(p))
                .map(Path::to_path_buf);
            match (path, root) {
                (Some(p), Some(root)) => open_conflict(app, ctx, &root, &p),
                _ => app.notify(ctx, "Git: the document is not in a git repository"),
            }
        }
        CMD_MERGE_FILES => {
            let ours = app.tabs[index].doc.path.as_ref();
            let ours = ours.map(|p| p.display().to_string()).unwrap_or_default();
            app.merge.form = Some([String::new(), ours, String::new(), String::new()]);
        }
        CMD_MERGE_SETUP => app.merge.setup = Some(setup::Setup::new()),
        _ if !shows(app, index) => app.notify(ctx, "No merge is open in this tab"),
        CMD_COMPLETE => complete(app, ctx, index),
        _ => step(app, index, id == CMD_NEXT),
    }
}

/// Whether tab `index` shows a merge.
pub fn shows(app: &App, index: usize) -> bool {
    app.merge.open.contains_key(&app.tabs[index].id)
}

/// Goes to the next (or previous) open conflict; to any part that differs
/// when none is open. Wraps around.
fn step(app: &mut App, index: usize, forward: bool) {
    let m = &app.merge.open[&app.tabs[index].id];
    let open: Vec<usize> = (0..m.model.parts.len())
        .filter(|&p| m.model.choice(p) == Choice::Open)
        .collect();
    let list = if open.is_empty() {
        (0..m.model.parts.len()).collect()
    } else {
        open
    };
    let next = match (m.current, forward) {
        (Some(c), true) => list.iter().find(|&&p| p > c).or(list.first()),
        (Some(c), false) => list.iter().rev().find(|&&p| p < c).or(list.last()),
        (None, true) => list.first(),
        (None, false) => list.last(),
    };
    if let Some(&p) = next {
        go_to(app, index, p);
    }
}

/// Shows part `p` in the columns and in the result.
fn go_to(app: &mut App, index: usize, p: usize) {
    let di = crate::views::document_index(app, index);
    let id = app.tabs[index].id;
    let Some(m) = app.merge.open.get_mut(&id) else {
        return;
    };
    m.current = Some(p);
    m.scroll_to = Some(m.model.row_of(p));
    let line = m.model.parts[p].at.start;
    let doc = &mut app.tabs[di].doc;
    let pos = doc.line_start(line);
    doc.set_caret(pos, false);
    app.tabs[index].view.reveal_caret = true;
    app.tabs[index].view.desired_col = None;
}

/// Saves the result, marks the file as resolved in git and goes back to
/// the plain editor (or closes the window git waits for).
fn complete(app: &mut App, ctx: &egui::Context, index: usize) {
    let di = crate::views::document_index(app, index);
    let id = app.tabs[index].id;
    let Some(m) = app.merge.open.get_mut(&id) else {
        return;
    };
    m.model.sync(&app.tabs[di].doc);
    let left = m.model.conflicts().1;
    if left > 0 {
        app.notify(ctx, format!("{} to resolve first", conflicts_text(left)));
        step(app, index, true);
        return;
    }
    if !app.save_tab(di, false) {
        return;
    }
    let git = app.merge.open.get(&id).and_then(|m| m.git.clone());
    close(app, index);
    if let Some((root, rel)) = git {
        crate::git::mark_resolved(app, ctx, &root, &rel);
    }
    if app.merge.waited_tab == Some(id) {
        set_exit(0);
        app.merge.waited_tab = None;
        // other documents opened in this window meanwhile are asked about
        if app.tabs.iter().any(|t| t.doc.is_dirty()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            app.close_window_now(ctx);
        }
    }
}

fn conflicts_text(n: usize) -> String {
    format!("{n} conflict{}", if n == 1 { "" } else { "s" })
}

/// Goes back to the plain editor; the result stays as it is.
fn close(app: &mut App, index: usize) {
    let tab = &mut app.tabs[index];
    app.merge.open.remove(&tab.id);
    for side in [OURS, BASE, THEIRS] {
        app.syntax.forget(syntax_id(tab.id, side));
    }
    tab.view.focus = true;
    // the colours of conflicts are the Git Panel's in a repository
    let di = crate::views::document_index(app, index);
    let path = app.tabs[di].doc.path.as_deref();
    if path.and_then(|p| app.git.root_of(p)).is_none() {
        app.tabs[di].view.conflicts = None;
    }
}

/// A tab was saved: a merge without open conflicts is then complete for
/// the program that waits for it.
pub fn saved(app: &mut App, index: usize) {
    let id = app.tabs[index].id;
    if app.merge.waited_tab != Some(id) {
        return;
    }
    if let Some(m) = app.merge.open.get_mut(&id) {
        m.model.sync(&app.tabs[index].doc);
        set_exit((m.model.conflicts().1 > 0) as i32);
    }
}

/// Every frame: what git answered, merges of closed tabs, the windows.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if let Some(found) = app.merge.channel.as_ref().and_then(|c| c.try_recv().ok()) {
        app.merge.channel = None;
        opened(app, ctx, found);
    }
    if app.merge.failed.is_some() {
        if ctx.cumulative_pass_nr() < 5 {
            ctx.request_repaint();
        } else if let Some(e) = app.merge.failed.take() {
            app.dialogs.message("Three-Way Merge", e);
        }
    }
    if !app.merge.open.is_empty() {
        let tabs = &app.tabs;
        let syntax = &mut app.syntax;
        app.merge.open.retain(|id, _| {
            let there = tabs.iter().any(|t| t.id == *id);
            if !there {
                for side in [OURS, BASE, THEIRS] {
                    syntax.forget(syntax_id(*id, side));
                }
            }
            there
        });
    }
    // the tab of the merge was closed: so is the window that was for it
    if let Some(id) = app.merge.waited_tab {
        if !app.tabs.iter().any(|t| t.id == id) {
            app.merge.waited_tab = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
    form_ui(app, ctx);
    setup::show(app, ctx);
}

/// The Three-Way Merge window.
fn form_ui(app: &mut App, ctx: &egui::Context) {
    let Some(mut fields) = app.merge.form.take() else {
        return;
    };
    let mut open = true;
    let mut go = false;
    let mut cancel = false;
    crate::os_window::simple(
        ctx,
        "merge-files",
        "Three-Way Merge",
        560.0,
        &mut open,
        |ui| {
            ui.label("Merges the changes two files made to the file both started from.");
            ui.add_space(6.0);
            for (i, (label, hint)) in [
                ("Base:", "The common original (may be left empty)"),
                ("Current:", "One changed version"),
                ("Incoming:", "The other changed version"),
                ("Result:", "Where to save the merge (empty: a new document)"),
            ]
            .into_iter()
            .enumerate()
            {
                path_field(
                    ui,
                    label,
                    hint,
                    &mut fields[i],
                    if i == 3 { Pick::Save } else { Pick::File },
                );
            }
            ui.add_space(8.0);
            button_row(ui, |ui| {
                cancel = ui.button("Cancel").clicked();
                let ready = [1, 2].iter().all(|&i| !fields[i].trim().is_empty());
                go = ui.add_enabled(ready, egui::Button::new("Merge")).clicked();
            });
        },
    );
    if go {
        let [base, ours, theirs, result] = fields.clone().map(|f| typed_path(&f));
        let files = Files {
            ours,
            theirs,
            base,
            result,
        };
        if !files.base.as_os_str().is_empty() && crate::drives::is_file(&files.base) == Some(false)
        {
            let e = format!("{}: the base file does not exist", files.base.display());
            app.dialogs.message("Three-Way Merge", e);
        } else if let Err(e) = open_files(app, &files) {
            app.dialogs.message("Three-Way Merge", e);
        } else {
            return;
        }
    }
    if open && !cancel {
        app.merge.form = Some(fields);
    }
}

/// A path as typed, without the quotes Windows' Copy as path puts around.
pub fn typed_path(text: &str) -> PathBuf {
    PathBuf::from(text.trim().trim_matches('"'))
}

/// The buttons at the bottom of a window as tall as its contents, from the
/// right.
pub fn button_row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add);
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    File,
    Folder,
    Save,
}

/// A labelled path to type, with a … button to pick it.
pub fn path_field(ui: &mut Ui, label: &str, hint: &str, text: &mut String, pick: Pick) {
    ui.horizontal(|ui| {
        let name = ui.add_sized([64.0, 20.0], egui::Label::new(label)).id;
        let width = ui.available_width() - 36.0;
        ui.add(
            egui::TextEdit::singleline(text)
                .hint_text(hint)
                .desired_width(width),
        )
        .labelled_by(name);
        let button = ui.button("…");
        crate::a11y::rename(&button, "Browse");
        #[cfg(not(target_arch = "wasm32"))]
        if button.clicked() {
            let mut dlg = rfd::FileDialog::new().set_title(label.trim_end_matches(':'));
            if let Some(dir) = typed_path(text)
                .parent()
                .filter(|d| crate::drives::is_dir(d) == Some(true))
            {
                dlg = dlg.set_directory(dir);
            }
            let picked = match pick {
                Pick::File => dlg.pick_file(),
                Pick::Folder => dlg.pick_folder(),
                Pick::Save => dlg.save_file(),
            };
            if let Some(p) = picked {
                *text = p.display().to_string();
            }
        }
    });
}

// ---- the view -----------------------------------------------------------------

/// The tab id a column is highlighted as (one no tab has).
fn syntax_id(tab: u64, side: usize) -> u64 {
    u64::MAX / 2 - tab * 3 - side as u64
}

enum Ask {
    Command(i32),
    Choose(usize, Choice),
    Go(usize),
    /// Every open conflict, where the choice can be made.
    All(Choice),
    Restart,
    Close,
}

const HEADER_H: f32 = 30.0;
const TITLE_H: f32 = 22.0;
const RULER_W: f32 = 12.0;
const SPLIT_H: f32 = 5.0;

const GREEN: Color32 = Color32::from_rgb(0x2E, 0xA0, 0x43);
const BLUE: Color32 = Color32::from_rgb(0x3B, 0x82, 0xD6);
const GREY: Color32 = Color32::from_rgb(0x80, 0x80, 0x80);
const ORANGE: Color32 = Color32::from_rgb(0xE0, 0x80, 0x20);

/// Draws the header and the columns of tab `index`'s merge; returns the
/// room below, for the editor with the result.
pub fn show(app: &mut App, ui: &mut Ui, index: usize) -> Ui {
    let tab_id = app.tabs[index].id;
    let di = crate::views::document_index(app, index);
    let t = app.theme;
    let colors = app.settings.colors;
    let full = ui.available_rect_before_wrap();
    let painter = ui.painter_at(full);
    let mut ask: Option<Ask> = None;

    let language = crate::lsp::language_of(app, di);
    let m = app.merge.open.get_mut(&tab_id).expect("a merge is shown");
    let before = app.tabs[di].doc.revision();
    m.model.sync(&app.tabs[di].doc);
    let (total, left) = m.model.conflicts();

    // the conflict markers in the result keep their colours and actions
    // outside a repository too, where the Git Panel does not look for them
    let in_git = app.tabs[di].doc.path.as_deref();
    if in_git.and_then(|p| app.git.root_of(p)).is_none() {
        let text = app.tabs[di].doc.text();
        let list = crate::git::conflicts::find(text.split('\n'));
        app.tabs[di].view.conflicts = (!list.is_empty()).then(|| std::sync::Arc::new(list));
    }

    // ---- the header
    let header = Rect::from_min_size(full.min, vec2(full.width(), HEADER_H));
    painter.rect_filled(header, 0.0, t.bg);
    let name = app.tabs[index].name();
    let read_only = app.tabs[index].view.read_only;
    let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(header.shrink2(vec2(8.0, 2.0))));
    hui.horizontal_centered(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let close = ui
                .button("✕")
                .on_hover_text("Close the merge editor; the result stays as it is");
            crate::a11y::rename(&close, "Close Merge Editor");
            if close.clicked() {
                ask = Some(Ask::Close);
            }
            let tip = if left > 0 {
                "Resolve every conflict first"
            } else if m.git.is_some() {
                "Save the result and mark the file as resolved in git"
            } else {
                "Save the result"
            };
            let button = egui::Button::new("Complete Merge");
            if ui
                .add_enabled(left == 0, button)
                .on_hover_text(tip)
                .on_disabled_hover_text(tip)
                .clicked()
            {
                ask = Some(Ask::Command(CMD_COMPLETE));
            }
            ui.menu_button("More", |ui| {
                let open = left > 0 && !read_only;
                for (label, choice) in [
                    ("Take Current for Open Conflicts", Choice::Ours),
                    ("Take Incoming for Open Conflicts", Choice::Theirs),
                    ("Combine Where Possible", Choice::Combined),
                ] {
                    if ui.add_enabled(open, egui::Button::new(label)).clicked() {
                        ask = Some(Ask::All(choice));
                    }
                }
                ui.separator();
                ui.checkbox(&mut m.show_base, "Show Base");
                if ui
                    .add_enabled(!read_only, egui::Button::new("Start Over"))
                    .on_hover_text("The merge as it was before anything was chosen (Undo brings the result back)")
                    .clicked()
                {
                    ask = Some(Ask::Restart);
                }
            });
            let any = !m.model.parts.is_empty();
            for (label, name, tip, id) in [
                ("↓", "Next Conflict", "Next Conflict (Alt+Down)", CMD_NEXT),
                ("↑", "Previous Conflict", "Previous Conflict (Alt+Up)", CMD_PREV),
            ] {
                let b = ui
                    .add_enabled(any, egui::Button::new(label))
                    .on_hover_text(tip);
                crate::a11y::rename(&b, name);
                if b.clicked() {
                    ask = Some(Ask::Command(id));
                }
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(format!("Merge: {name}")).strong());
                ui.add_space(8.0);
                let (text, colour) = if left > 0 {
                    (
                        format!("{} left of {total}", conflicts_text(left)),
                        ORANGE,
                    )
                } else if total > 0 {
                    ("All conflicts are resolved".to_string(), GREEN)
                } else {
                    ("Merged without conflicts".to_string(), GREEN)
                };
                ui.add(egui::Label::new(egui::RichText::new(text).color(colour)).truncate());
            });
        });
    });

    // ---- the splitter between the columns and the result
    let room = Rect::from_min_max(pos2(full.left(), header.bottom()), full.max);
    let split_y =
        room.top() + (room.height() * m.share).clamp(60.0, (room.height() - 60.0).max(60.0));
    let split = Rect::from_min_size(pos2(full.left(), split_y), vec2(full.width(), SPLIT_H));
    let resp = ui.interact(
        split,
        ui.scope_id().with(("merge_split", tab_id)),
        Sense::drag(),
    );
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
        m.share = ((p.y - room.top()) / room.height()).clamp(0.1, 0.9);
    }
    painter.rect_filled(split, 0.0, t.edge);

    // ---- the columns
    let top = Rect::from_min_max(room.min, pos2(full.right(), split.top()));
    painter.rect_filled(top, 0.0, colors.bg);
    let content = Rect::from_min_max(
        pos2(top.left(), top.top() + TITLE_H),
        pos2(top.right() - RULER_W, top.bottom()),
    );
    let sides: &[usize] = if m.show_base {
        &[OURS, BASE, THEIRS]
    } else {
        &[OURS, THEIRS]
    };
    let width = content.width() / sides.len() as f32;
    let column = |n: usize| {
        Rect::from_min_max(
            pos2(content.left() + width * n as f32, content.top()),
            pos2(content.left() + width * (n + 1) as f32, content.bottom()),
        )
    };
    let side_colour = |side: usize| [GREEN, GREY, BLUE][side];
    painter.rect_filled(
        Rect::from_min_size(top.min, vec2(top.width(), TITLE_H)),
        0.0,
        t.bg,
    );
    for (n, &side) in sides.iter().enumerate() {
        let r = Rect::from_min_size(pos2(column(n).left(), top.top()), vec2(width, TITLE_H));
        painter.rect_filled(
            Rect::from_min_max(pos2(r.left(), r.bottom() - 2.0), r.max),
            0.0,
            side_colour(side),
        );
        let what = ["Current", "Base", "Incoming"][side];
        let own = &m.model.names[side];
        let title = if own.starts_with(what) {
            own.clone()
        } else {
            format!("{what} ({own})")
        };
        painter.with_clip_rect(r.shrink2(vec2(2.0, 0.0))).text(
            pos2(r.left() + 8.0, r.center().y - 1.0),
            Align2::LEFT_CENTER,
            &title,
            FontId::proportional(12.5),
            t.text,
        );
        crate::a11y::label(ui, ui.scope_id().with(("merge_title", side)), r, &title);
    }

    let font = app.settings.font_style.font(app.settings.font_size, false);
    let row_h = (ui.fonts_mut(|f| f.row_height(&font)).ceil() + 2.0).max(18.0);
    let char_w = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    let longest = m.model.lines.iter().map(Vec::len).max().unwrap_or(1);
    let digits = longest.max(1).ilog10() as usize + 1;
    let gutter_w = (digits.max(3) as f32 + 1.5) * char_w;
    let ext_theme = app.extensions.store.theme();
    let syntax = &mut app.syntax;
    let choices: Vec<Choice> = (0..m.model.parts.len())
        .map(|p| m.model.choice(p))
        .collect();

    let mut body = ui.new_child(egui::UiBuilder::new().max_rect(content));
    body.set_clip_rect(content.intersect(ui.clip_rect()));
    let mut area = egui::ScrollArea::vertical()
        .id_salt(("merge", tab_id))
        .auto_shrink([false, false]);
    if let Some(r) = m.scroll_to.take() {
        area = area.vertical_scroll_offset(r.saturating_sub(1) as f32 * row_h);
    }
    let model = &m.model;
    let (current, h_off) = (m.current, m.h_off);
    let mut visible = 0..0;
    area.show_rows(&mut body, row_h, model.rows.len(), |ui, range| {
        visible = range.clone();
        let y0 = ui.min_rect().top();
        let painter = ui.painter().clone();
        for (n, &side) in sides.iter().enumerate() {
            let col = column(n);
            // the lines of this column that show, for their colours
            let lines = model.rows[range.clone()].iter().filter_map(|r| match r {
                Row::Lines(l, _) => l[side],
                Row::Head(_) => None,
            });
            let (first, last) = lines.fold((usize::MAX, 0), |(a, b), l| (a.min(l), b.max(l + 1)));
            let runs = if first < last {
                let id = syntax_id(tab_id, side);
                syntax.lines(
                    id,
                    language,
                    &model.docs[side],
                    ext_theme,
                    first,
                    last,
                    &|_| 0..usize::MAX,
                )
            } else {
                Vec::new()
            };
            for (k, row) in model.rows[range.clone()].iter().enumerate() {
                let r = Rect::from_min_size(
                    pos2(col.left(), y0 + k as f32 * row_h),
                    vec2(width, row_h),
                );
                let gut = Rect::from_min_size(r.min, vec2(gutter_w, row_h));
                match row {
                    Row::Head(p) => {
                        let id = ui.scope_id().with(("merge_head", side, *p));
                        head_ui(
                            ui,
                            &painter,
                            r,
                            id,
                            model,
                            *p,
                            side,
                            choices[*p],
                            &t,
                            read_only,
                            m.show_base,
                            &mut ask,
                        );
                    }
                    Row::Lines(at, part) => {
                        painter.rect_filled(gut, 0.0, colors.margin_bg);
                        let text_r = Rect::from_min_max(pos2(gut.right(), r.top()), r.max);
                        let changed =
                            part.is_some_and(|p| changed_side(model.parts[p].chunk.who, side));
                        if changed {
                            let chosen = part.is_some_and(|p| takes(choices[p], side));
                            let k = if chosen { 0.26 } else { 0.13 };
                            painter.rect_filled(text_r, 0.0, side_colour(side).gamma_multiply(k));
                        }
                        let Some(line) = at[side] else {
                            hatch(&painter.with_clip_rect(r), r, colors.margin_bg);
                            continue;
                        };
                        painter.text(
                            pos2(gut.right() - char_w * 0.5, r.center().y),
                            Align2::RIGHT_CENTER,
                            (line + 1).to_string(),
                            font.clone(),
                            if part.is_some() && *part == current {
                                colors.fg
                            } else {
                                colors.margin_fg
                            },
                        );
                        let text = &model.lines[side][line];
                        let run = line.checked_sub(first).and_then(|i| runs.get(i));
                        let job = crate::compare::line_job(
                            text,
                            run.map(|v| v.as_slice()),
                            &font,
                            colors.fg,
                        );
                        let galley = ui.fonts_mut(|f| f.layout_job(job));
                        let p = painter.with_clip_rect(text_r.intersect(content));
                        let x0 = gut.right() + 6.0 - h_off;
                        // the words this side changed, stronger
                        if let (true, true, Some(base)) = (changed, side != BASE, at[BASE]) {
                            let (_, marks) = crate::compare::inline(
                                &model.lines[BASE][base],
                                text,
                                Default::default(),
                            );
                            for mark in marks {
                                let x = |c: usize| {
                                    x0 + galley.pos_from_cursor(egui::text::CCursor::new(c)).min.x
                                };
                                let (a, b) = (x(mark.start), x(mark.end));
                                p.rect_filled(
                                    Rect::from_min_max(
                                        pos2(a, r.top()),
                                        pos2(b.max(a + 2.0), r.bottom()),
                                    ),
                                    1.0,
                                    side_colour(side).gamma_multiply(0.35),
                                );
                            }
                        }
                        p.galley(
                            pos2(x0, r.center().y - galley.size().y / 2.0),
                            galley,
                            colors.fg,
                        );
                        if let Some(part) = part {
                            let id = ui.scope_id().with(("merge_line", side, line));
                            let resp = ui.interact(r, id, Sense::click());
                            crate::a11y::item(&resp, &format!("Line {}: {text}", line + 1), false);
                            if resp.clicked() {
                                ask = Some(Ask::Go(*part));
                            }
                        }
                    }
                }
            }
        }
    });
    for n in 1..sides.len() {
        let x = column(n).left();
        painter.vline(x, top.y_range(), Stroke::new(1.0, t.line));
    }
    if ui.rect_contains_pointer(content) {
        let d = crate::autoscroll::wheel(ui, [true, false]);
        let shift = ui.input(|i| i.modifiers.shift);
        let dx = if shift && d.x == 0.0 { d.y } else { d.x };
        m.h_off = (m.h_off - dx).max(0.0);
    }

    // ---- the ruler: where the parts are, open conflicts in orange
    let ruler = Rect::from_min_max(pos2(content.right(), content.top()), top.max);
    painter.rect_filled(ruler, 0.0, colors.margin_bg);
    let rows = m.model.rows.len().max(1) as f32;
    let ry = |row: f32| ruler.top() + ruler.height() * row / rows;
    let mut start_of: Option<(usize, usize)> = None;
    let mut spans = Vec::new();
    for (i, row) in m.model.rows.iter().enumerate() {
        let part = match row {
            Row::Head(p) => Some(*p),
            Row::Lines(_, p) => *p,
        };
        if start_of.map(|s| s.0) != part {
            spans.extend(start_of.take().map(|(p, a)| (p, a, i)));
            start_of = part.map(|p| (p, i));
        }
    }
    spans.extend(start_of.map(|(p, a)| (p, a, m.model.rows.len())));
    for (p, a, b) in spans {
        let colour = match (choices[p], m.model.parts[p].chunk.who) {
            (Choice::Open, _) => ORANGE,
            (_, Who::Ours) => GREEN,
            (_, Who::Theirs) => BLUE,
            _ => GREY,
        };
        let (a, b) = (ry(a as f32), ry(b as f32));
        painter.rect_filled(
            Rect::from_x_y_ranges(ruler.x_range().shrink(2.0), a..=b.max(a + 2.0)),
            0.0,
            colour,
        );
    }
    painter.rect_stroke(
        Rect::from_x_y_ranges(
            ruler.x_range(),
            ry(visible.start as f32)..=ry(visible.end as f32),
        ),
        0.0,
        Stroke::new(1.0, t.dim_text),
        StrokeKind::Inside,
    );
    let resp = ui.interact(
        ruler,
        ui.scope_id().with(("merge_ruler", tab_id)),
        Sense::click_and_drag(),
    );
    if let Some(p) = resp
        .interact_pointer_pos()
        .filter(|_| resp.clicked() || resp.dragged())
    {
        let row = ((p.y - ruler.top()) / ruler.height() * rows).max(0.0) as usize;
        m.scroll_to = Some(row.min(m.model.rows.len()));
    }

    // ---- what was clicked
    let doc = &mut app.tabs[di].doc;
    match ask {
        Some(Ask::Choose(p, choice)) => {
            m.model.choose(doc, p, choice);
            m.current = Some(p);
            let pos = doc.line_start(m.model.parts[p].at.start);
            doc.set_caret(pos, false);
            app.tabs[index].view.reveal_caret = true;
        }
        Some(Ask::All(choice)) => {
            doc.begin_undo_group();
            for p in 0..m.model.parts.len() {
                let can = choice != Choice::Combined || m.model.parts[p].combined.is_some();
                if can && m.model.choice(p) == Choice::Open {
                    m.model.choose(doc, p, choice);
                }
            }
            doc.end_undo_group();
        }
        Some(Ask::Restart) => m.model.restart(doc),
        Some(Ask::Go(p)) => go_to(app, index, p),
        Some(Ask::Command(id)) => {
            if index != app.active {
                app.activate(index);
            }
            app.pending_commands.push(id);
            ui.ctx().request_repaint();
        }
        Some(Ask::Close) => close(app, index),
        None => {}
    }
    if app.tabs[di].doc.revision() != before {
        ui.ctx().request_repaint();
    }

    let below = Rect::from_min_max(pos2(full.left(), split.bottom()), full.max);
    let mut rest = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("merge_result")
            .max_rect(below),
    );
    rest.set_clip_rect(below.intersect(ui.clip_rect()));
    ui.allocate_rect(Rect::from_min_max(full.min, split.max), Sense::hover());
    rest
}

/// Whether a column differs from the base (or, for the base, from what a
/// side has).
fn changed_side(who: Who, side: usize) -> bool {
    match side {
        OURS => matches!(who, Who::Ours | Who::Both | Who::Conflict),
        THEIRS => matches!(who, Who::Theirs | Who::Both | Who::Conflict),
        _ => who != Who::Same,
    }
}

/// Whether the result has a column's lines.
fn takes(choice: Choice, side: usize) -> bool {
    match side {
        OURS => choice.has_ours(),
        THEIRS => choice.has_theirs(),
        _ => choice == Choice::Base,
    }
}

/// A gap: lines the column does not have.
fn hatch(painter: &egui::Painter, r: Rect, colour: Color32) {
    let mut x = r.left() - r.height();
    while x < r.right() {
        painter.line_segment(
            [pos2(x, r.bottom()), pos2(x + r.height(), r.top())],
            Stroke::new(1.0, colour),
        );
        x += 6.0;
    }
}

/// The row above a part in one column: the box that takes the side, or the
/// base's state and actions.
#[allow(clippy::too_many_arguments)]
fn head_ui(
    ui: &mut Ui,
    painter: &egui::Painter,
    r: Rect,
    id: egui::Id,
    model: &Model,
    p: usize,
    side: usize,
    choice: Choice,
    t: &crate::theme::Theme,
    read_only: bool,
    base_shown: bool,
    ask: &mut Option<Ask>,
) {
    let who = model.parts[p].chunk.who;
    let bg = if choice == Choice::Open {
        ORANGE.gamma_multiply(0.28)
    } else {
        t.soft_bg
    };
    painter.rect_filled(r, 0.0, bg);
    let painter = painter.with_clip_rect(r.intersect(painter.clip_rect()));
    let mut x = r.left() + 8.0;
    // a clickable text, with a box when it can be ticked; returns a click
    let mut item = |ui: &mut Ui, n: usize, text: &str, says: &str, tick: Option<bool>| -> bool {
        let galley = painter.layout_no_wrap(text.to_string(), FontId::proportional(12.0), t.text);
        let box_w = if tick.is_some() { 18.0 } else { 0.0 };
        let area = Rect::from_min_size(
            pos2(x, r.top()),
            vec2(box_w + galley.size().x + 6.0, r.height()),
        );
        x = area.right() + 6.0;
        let resp = ui.interact(area.intersect(r), id.with(n), Sense::click());
        let colour = if resp.hovered() { t.accent } else { t.text };
        if let Some(on) = tick {
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::accesskit::Role::CheckBox, true, on, says)
            });
            let b = Rect::from_center_size(
                pos2(area.left() + 7.0, r.center().y),
                egui::Vec2::splat(12.0),
            );
            painter.rect(
                b,
                2.0,
                t.ctrl_bg,
                Stroke::new(1.0, colour),
                StrokeKind::Inside,
            );
            if on {
                let mark = Stroke::new(2.0, colour);
                let (a, c, d) = (
                    b.min + vec2(2.5, 6.0),
                    b.min + vec2(5.0, 9.0),
                    b.min + vec2(9.5, 3.0),
                );
                painter.line_segment([a, c], mark);
                painter.line_segment([c, d], mark);
            }
        } else {
            crate::a11y::button(&resp, says);
            painter.hline(
                area.left()..=area.right() - 6.0,
                r.center().y + galley.size().y / 2.0 - 1.0,
                Stroke::new(1.0, colour.gamma_multiply(0.6)),
            );
        }
        painter.galley_with_override_text_color(
            pos2(area.left() + box_w, r.center().y - galley.size().y / 2.0),
            galley,
            colour,
        );
        resp.clicked() && !read_only
    };
    let state = match (choice, who) {
        (Choice::Open, _) => "Conflict",
        (Choice::Edited, _) => "Edited by hand",
        (Choice::Combined, _) => "Combined",
        (Choice::Base, _) => "Base kept",
        (_, Who::Conflict) => "Resolved",
        (_, Who::Both) => "Same change",
        _ => "Changed",
    };
    if side == BASE {
        if item(
            ui,
            0,
            "Base",
            &format!("Take the base, change {}", p + 1),
            Some(choice == Choice::Base),
        ) {
            *ask = Some(Ask::Choose(p, model.toggled(p, BASE)));
        }
    } else if changed_side(who, side) && !(who == Who::Both && side == THEIRS) {
        let what = if side == OURS { "Current" } else { "Incoming" };
        let on = takes(choice, side);
        // which of the two comes first in the result
        let order = match choice {
            Choice::OursTheirs => [" (1st)", "", " (2nd)"][side],
            Choice::TheirsOurs => [" (2nd)", "", " (1st)"][side],
            _ => "",
        };
        let says = format!("Take {what}, change {}", p + 1);
        if item(ui, 0, &format!("{what}{order}"), &says, Some(on)) {
            *ask = Some(Ask::Choose(p, model.toggled(p, side)));
        }
    }
    // the last thing in the middle column, or in the first without a base
    if side == if base_shown { BASE } else { OURS } {
        if model.parts[p].combined.is_some()
            && choice != Choice::Combined
            && item(
                ui,
                1,
                "Combine",
                &format!("Combine both sides, change {}", p + 1),
                None,
            )
        {
            *ask = Some(Ask::Choose(p, Choice::Combined));
        }
        painter.text(
            pos2(r.right() - 8.0, r.center().y),
            Align2::RIGHT_CENTER,
            state,
            FontId::proportional(12.0),
            if choice == Choice::Open {
                t.text
            } else {
                t.dim_text
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_as_typed_or_pasted() {
        assert_eq!(
            typed_path(" \"C:\\a b\\c.txt\" "),
            Path::new("C:\\a b\\c.txt")
        );
        assert_eq!(typed_path(""), Path::new(""));
    }

    #[test]
    fn commands_are_its_own() {
        for (_, id) in palette_entries() {
            assert!(handles(id));
            assert!(!crate::compare::handles(id) && !crate::git::handles(id));
        }
    }
}
