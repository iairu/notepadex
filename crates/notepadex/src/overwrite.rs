//! Asks before a save undoes what another program wrote.
//!
//! [`crate::saving`] and [`crate::huge_view`] look at the file right before
//! they write it, whatever Preferences > MISC. > File Status Auto-Detection
//! says. When it is no longer the file the document was read from or saved
//! to, nothing is written and the user chooses here: see the differences,
//! merge the two texts, save over the file all the same, save under another
//! name, or not at all. A tab or window that closes waits for the answer.
//!
//! In the web app the browser looks, in the same step in which it writes
//! (`platform/web_fs.rs`). A note in the browser's storage is looked at too:
//! another tab of the browser may have changed it.

use crate::app::App;
use crate::file_watch::Stamp;
use nex_core::{Document, Encoding};
use std::path::PathBuf;

struct Question {
    /// [`nex_core::Document::lineage`]: a document can move to another tab.
    lineage: u64,
    path: PathBuf,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    backs_up: bool,
    /// The file as it is now. Changed once more, it is asked about again.
    stamp: Stamp,
    /// Its text, when Compare and Merge can show it.
    theirs: Option<Document>,
    /// The window was to close after the save.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    exits: bool,
}

#[derive(Default)]
pub struct Questions(
    Vec<Question>,
    /// Answered: the text gets the keyboard back once the box is gone.
    bool,
);

#[cfg(not(target_arch = "wasm32"))]
impl Questions {
    pub fn any(&self) -> bool {
        !self.0.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Compare,
    Merge,
    Overwrite,
    SaveAs,
    Cancel,
}

/// Whether the user is being asked about the document of tab `index`.
pub fn asks(app: &App, index: usize) -> bool {
    let questions = &app.overwrites.0;
    !questions.is_empty()
        && app.tabs.get(index).is_some_and(|t| {
            let lineage = t.doc.lineage();
            questions.iter().any(|q| q.lineage == lineage)
        })
}

/// The text of a file that `doc` is saved to: in the document's own code
/// page, which cannot be told from the bytes.
fn read(doc: &Document, bytes: &[u8]) -> Document {
    let code_page = |e: Encoding| matches!(e, Encoding::Ansi | Encoding::CodePage(_));
    let found = Document::from_bytes(bytes);
    if code_page(found.encoding) && code_page(doc.encoding) {
        return Document::from_bytes_as(bytes, Some(doc.encoding));
    }
    found
}

/// Whether `bytes` still are the text `doc` was read from or saved as: the
/// file was only touched, or written again as it was.
pub fn has_saved_text(doc: &Document, bytes: &[u8]) -> bool {
    doc.format.is_none()
        && doc.encryption().is_none()
        && doc
            .saved_text()
            .is_some_and(|text| text == read(doc, bytes).text())
}

/// Asks about the document of tab `index`, which was to be saved to `path`.
/// `there`: what the file has now, when it was read.
pub fn ask(
    app: &mut App,
    index: usize,
    path: PathBuf,
    backs_up: bool,
    stamp: Stamp,
    there: Option<Vec<u8>>,
    exits: bool,
) {
    let tab = &app.tabs[index];
    let (id, doc) = (tab.id, &tab.doc);
    // a workbook, a file with a password: nothing to compare as text
    let plain = doc.format.is_none() && doc.encryption().is_none();
    let theirs = there
        .filter(|b| plain && !nex_core::age::is_encrypted(b))
        .map(|b| read(doc, &b));
    let lineage = doc.lineage();
    app.watch.told(id, path.clone(), stamp);
    app.overwrites.0.retain(|q| q.lineage != lineage);
    app.overwrites.0.push(Question {
        lineage,
        path,
        backs_up,
        stamp,
        theirs,
        exits,
    });
}

/// Every frame: the question that is open.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let Some(q) = app.overwrites.0.first() else {
        if app.overwrites.1 {
            // (egui takes the focus from what is behind a modal box)
            if ctx.memory(|m| m.top_modal_layer().is_none()) {
                app.overwrites.1 = false;
                app.tab().view.focus = true;
            }
            ctx.request_repaint();
        }
        return;
    };
    let lineage = q.lineage;
    let Some(index) = app.tabs.iter().position(|t| t.doc.lineage() == lineage) else {
        // closed or loaded again meanwhile
        app.overwrites.0.remove(0);
        return;
    };
    if app.active != index && !crate::views::has_twin(app, index) {
        app.activate(index);
    }
    let q = &app.overwrites.0[0];
    let readable = q.theirs.is_some();
    // (a note in the browser's storage has no time)
    let dated = q
        .stamp
        .filter(|_| !crate::notes::stored_in_browser(&q.path));
    let when = dated.and_then(|(time, _)| {
        let since = time
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .ok()?;
        Some(crate::file_prefs::when(
            i64::try_from(since.as_millis()).ok()?,
        ))
    });
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("overwrite_changed")).show(ctx, |ui| {
        ui.set_width(crate::narrow::width(ui.ctx(), 480.0));
        ui.heading("Another program changed this file");
        ui.add_space(8.0);
        ui.strong(crate::remote::shown(&q.path));
        ui.add_space(4.0);
        ui.label(
            "The file is not as it was when you opened or last saved it here. \
             Overwriting it would undo the other program's changes.",
        );
        if let Some(when) = when {
            ui.add_space(4.0);
            ui.weak(format!("Changed on disk: {when}"));
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let mut button = |ui: &mut egui::Ui, text: &str, a: Answer, about: &str| {
                let r = ui.add(egui::Button::new(text).min_size(egui::vec2(75.0, 22.0)));
                let r = r.on_hover_text(about);
                if r.clicked() {
                    answer = Some(a);
                }
                r
            };
            if readable {
                let about = "Do not save yet, and show both texts side by side";
                button(ui, "Compare", Answer::Compare, about);
                let about = "Bring your changes and the other program's together, \
                             then save the result";
                button(ui, "Merge...", Answer::Merge, about);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let cancel = button(ui, "Cancel", Answer::Cancel, "Do not save");
                let about = "Save your text to another file";
                button(ui, "Save As...", Answer::SaveAs, about);
                let about = "Save your text; the other program's changes are lost";
                button(ui, "Overwrite", Answer::Overwrite, about);
                // (Enter, typed on after Ctrl+S, loses nothing)
                if ui.memory(|m| m.focused().is_none()) {
                    cancel.request_focus();
                }
            });
        });
    });
    if modal.should_close() {
        answer = answer.or(Some(Answer::Cancel));
    }
    let Some(answer) = answer else {
        return;
    };
    let q = app.overwrites.0.remove(0);
    // the buttons had the keyboard: typing goes on in the text
    app.overwrites.1 = true;
    if !go_on(app, index, q, answer) {
        app.stop_closing();
    }
    ctx.request_repaint();
}

/// Does what was chosen. False when nothing is being saved.
fn go_on(app: &mut App, index: usize, q: Question, answer: Answer) -> bool {
    match answer {
        Answer::Cancel => false,
        Answer::SaveAs => app.save_in_background(index, true),
        #[cfg(target_arch = "wasm32")]
        Answer::Overwrite => {
            let id = app.tabs[index].id;
            // what the user has seen may be written over
            app.watch.hold(id, q.path, q.stamp, false);
            app.save_in_background(index, false) || crate::lossy_save::asks(app, index)
        }
        #[cfg(target_arch = "wasm32")]
        Answer::Compare => {
            if let Some(theirs) = q.theirs {
                crate::compare::compare_with_file_text(app, q.path, theirs.text());
            }
            false
        }
        #[cfg(not(target_arch = "wasm32"))]
        Answer::Overwrite => {
            if app.tabs[index].doc.is_outside() {
                return crate::huge_view::save_over(app, index, q.path, q.stamp);
            }
            let begun = crate::saving::start_over(app, index, q.path, q.backs_up, q.stamp);
            if begun.is_some() && q.exits {
                crate::saving::exit_once_saved(app);
            }
            begun.is_some()
        }
        #[cfg(not(target_arch = "wasm32"))]
        Answer::Compare => {
            crate::compare::compare_with_file(app, q.path);
            false
        }
        Answer::Merge => {
            let tab = &app.tabs[index];
            let id = tab.id;
            let base = app.watch.is_based(id).then(|| tab.doc.saved_text());
            if let Some(theirs) = q.theirs {
                crate::merge::open_changed(app, index, base.flatten().as_deref(), theirs);
                // the result has the other program's changes in it
                app.watch.hold(id, q.path, q.stamp, false);
            }
            false
        }
    }
}
