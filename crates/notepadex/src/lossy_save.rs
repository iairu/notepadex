//! Asks before a save loses characters.
//!
//! A file in ANSI or another character set holds only the characters of
//! that set, and any other would be saved as "?". [`nex_core::Document`]
//! refuses to write such a file ([`Document::lost_characters`]); here the
//! user chooses: save as UTF-8, which holds them all, save all the same, or
//! not at all. The save then goes on where it stopped, and so does closing
//! the tab or the window that waits for it.
//!
//! [`Document::lost_characters`]: nex_core::Document::lost_characters

use crate::app::App;
use nex_core::{Encoding, Lost, Selection};
use std::path::PathBuf;

/// What was to be done with the document.
pub enum Then {
    /// Save it to `path`, see `crate::saving::start_to`.
    #[cfg(not(target_arch = "wasm32"))]
    Save {
        path: PathBuf,
        becomes: bool,
        backs_up: bool,
    },
    /// The web app: save it from the start, with Save As when `true`.
    #[cfg(target_arch = "wasm32")]
    Again(bool),
    /// Save a Copy As: the document stays as it is.
    Copy(PathBuf),
}

struct Question {
    /// [`nex_core::Document::lineage`]: a document can move to another tab.
    lineage: u64,
    lost: Lost,
    then: Then,
}

#[derive(Default)]
pub struct Questions(
    Vec<Question>,
    /// Answered: the text gets the keyboard back once the box is gone.
    bool,
);

impl Questions {
    pub fn any(&self) -> bool {
        !self.0.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Utf8,
    Anyway,
    ShowFirst,
    Cancel,
}

/// Whether the user is being asked about the document of tab `index`.
pub fn asks(app: &App, index: usize) -> bool {
    app.lossy.any()
        && app.tabs.get(index).is_some_and(|t| {
            let lineage = t.doc.lineage();
            app.lossy.0.iter().any(|q| q.lineage == lineage)
        })
}

/// Asks about the document of tab `index`, whose encoding cannot hold all
/// of its characters.
pub fn ask(app: &mut App, index: usize, then: Then) {
    let doc = &app.tabs[index].doc;
    let Some(lost) = doc.lost_characters() else {
        return;
    };
    let lineage = doc.lineage();
    app.lossy.0.retain(|q| q.lineage != lineage);
    app.lossy.0.push(Question {
        lineage,
        lost,
        then,
    });
}

/// The web app is about to save tab `index`: true when it asks first.
#[cfg(target_arch = "wasm32")]
pub fn before_web_save(app: &mut App, index: usize, ask_name: bool) -> bool {
    let doc = &app.tabs[index].doc;
    // notes in the browser's storage are kept as text
    let as_text = !ask_name
        && doc
            .path
            .as_deref()
            .is_some_and(crate::notes::stored_in_browser);
    if as_text || doc.lost_characters().is_none() {
        return false;
    }
    ask(app, index, Then::Again(ask_name));
    true
}

/// The web app could not save tab `index`: true when that is because
/// characters would be lost, which it asks about now.
#[cfg(target_arch = "wasm32")]
pub fn ask_again(app: &mut App, index: usize, e: &std::io::Error) -> bool {
    let lossy = Lost::is_reason(e);
    if lossy {
        ask(app, index, Then::Again(false));
    }
    lossy
}

/// "ANSI (Windows-1252)".
fn encoding_name(encoding: Encoding) -> String {
    let name = encoding.display_name();
    match encoding {
        Encoding::Ansi => format!(
            "{name} ({})",
            Encoding::CodePage(nex_core::ansi_code_page()).display_name()
        ),
        _ => name.to_string(),
    }
}

/// The first of the characters, those that cannot be seen by number.
fn listed(chars: &[char]) -> String {
    const SHOWN: usize = 12;
    let mut out: Vec<String> = chars
        .iter()
        .take(SHOWN)
        .map(|c| {
            if c.is_control() || c.is_whitespace() || ('\u{200B}'..='\u{200F}').contains(c) {
                format!("U+{:04X}", *c as u32)
            } else {
                c.to_string()
            }
        })
        .collect();
    if chars.len() > SHOWN {
        out.push(crate::said!("and {} more", chars.len() - SHOWN));
    }
    out.join("  ")
}

/// Every frame: the question that is open.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let Some(q) = app.lossy.0.first() else {
        if app.lossy.1 {
            // (egui takes the focus from what is behind a modal box)
            if ctx.memory(|m| m.top_modal_layer().is_none()) {
                app.lossy.1 = false;
                app.tab().view.focus = true;
            }
            ctx.request_repaint();
        }
        return;
    };
    let lineage = q.lineage;
    let Some(index) = app.tabs.iter().position(|t| t.doc.lineage() == lineage) else {
        // closed or loaded again meanwhile
        app.lossy.0.remove(0);
        return;
    };
    if app.active != index && !crate::views::has_twin(app, index) {
        app.activate(index);
    }
    let q = &app.lossy.0[0];
    let doc = &app.tabs[index].doc;
    let encoding = encoding_name(q.lost.encoding);
    let first = q.lost.chars.first().copied();
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("lossy_save")).show(ctx, |ui| {
        ui.set_width(crate::narrow::width(ui.ctx(), 440.0));
        ui.heading("Some characters would be lost");
        ui.add_space(8.0);
        ui.label(format!(
            "\"{}\" is saved as {encoding}, which cannot hold {}:",
            app.tabs[index].name(),
            match q.lost.count {
                1 => "a character of the text".to_string(),
                n => format!("{n} characters of the text"),
            }
        ));
        ui.add_space(4.0);
        ui.strong(listed(&q.lost.chars));
        ui.add_space(4.0);
        ui.label("UTF-8 keeps them. Otherwise each is saved as \"?\".");
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let mut button = |ui: &mut egui::Ui, text: &str, a: Answer| {
                let r = ui.add(egui::Button::new(text).min_size(egui::vec2(75.0, 22.0)));
                if r.clicked() {
                    answer = Some(a);
                }
                r
            };
            button(ui, "Show First", Answer::ShowFirst)
                .on_hover_text("Do not save, and select the first of these characters");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                button(ui, "Cancel", Answer::Cancel);
                button(ui, "Save Anyway", Answer::Anyway);
                let utf8 = button(ui, "Save as UTF-8", Answer::Utf8);
                if ui.memory(|m| m.focused().is_none()) {
                    utf8.request_focus();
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
    let start = first
        .filter(|_| answer == Answer::ShowFirst)
        .and_then(|first| doc.text().chars().position(|c| c == first));
    let q = app.lossy.0.remove(0);
    // the buttons had the keyboard: typing goes on in the text
    app.lossy.1 = true;
    match answer {
        Answer::Utf8 | Answer::Anyway => go_on(app, index, q, answer == Answer::Utf8),
        Answer::ShowFirst | Answer::Cancel => {
            app.stop_closing();
            if let Some(at) = start {
                let tab = &mut app.tabs[index];
                tab.doc.extra.clear();
                tab.doc.sel = Selection {
                    anchor: at,
                    caret: at + 1,
                };
                tab.view.reveal_caret = true;
            }
        }
    }
    ctx.request_repaint();
}

/// Does what was asked for, now that it is known how.
fn go_on(app: &mut App, index: usize, q: Question, utf8: bool) {
    let doc = &mut app.tabs[index].doc;
    if let Then::Copy(path) = &q.then {
        let encoding = if utf8 { Encoding::Utf8 } else { doc.encoding };
        let written = doc
            .file_bytes_in(encoding)
            .and_then(|bytes| crate::platform::write_copy(path, bytes));
        if let Err(e) = written {
            app.dialogs.message("Save failed", e.to_string());
        }
        return;
    }
    if utf8 {
        doc.encoding = Encoding::Utf8;
        doc.mark_dirty();
    } else {
        // (what came into the text since is asked about)
        doc.accept_loss(&q.lost.chars);
    }
    let begun = match q.then {
        #[cfg(not(target_arch = "wasm32"))]
        Then::Save {
            path,
            becomes,
            backs_up,
        } => {
            // a script's save_as gave the document its old file back
            let becomes = becomes || app.tabs[index].doc.path.as_ref() != Some(&path);
            crate::saving::start_to(app, index, path, becomes, backs_up).is_some()
        }
        #[cfg(target_arch = "wasm32")]
        Then::Again(ask) => {
            let id = app.tabs[index].id;
            let saved = app.save_in_background(index, ask);
            if !saved && !app.lossy.any() {
                // the browser asks where: the tab closes after that
                crate::platform::close_once_saved(id);
            }
            saved
        }
        Then::Copy(_) => true,
    };
    if !begun && !app.lossy.any() {
        app.stop_closing();
    }
}
