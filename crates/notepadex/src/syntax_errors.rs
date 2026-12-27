//! Preferences > Highlighting > Incorrect Syntax: what a document's grammar
//! cannot make sense of gets a red wavy underline while it is typed, with
//! the reason as its tooltip, in every language with a grammar that can be
//! trusted ([`nex_syntax::errors::trust`]). No language server is needed.
//! Where one, or a task (`crate::build_errors`), reports an error on the
//! same line, its message is shown instead. (Batch, AutoIt, NSIS and others without a grammar are checked
//! by NotepadEX's own engine, `nex_lsp::builtin`.)
//!
//! Typing never waits for this. The syntax tree is the one of the
//! highlighting; while keys come in, the mistakes found before only move
//! along with the text, and it is looked through again once it rests
//! ([`REST`]), in the background when it is long.

use crate::app::App;
use crate::lsp_ui::Squiggle;
use nex_core::{Change, Document, Language, TextState};
use nex_syntax::errors::{trust, Trust};
use nex_syntax::{DocSyntax, SyntaxError};
use std::sync::Arc;

/// The check box on the Highlighting page.
pub const SETTING: &str = "IDC_CHECK_SYNTAXERRORS";

/// Seconds without a change after which the text is looked through: what is
/// half typed is not a mistake yet.
const REST: f64 = 0.5;

/// Bytes of spaces between a mistake and a change that may put it right.
const NEAR: usize = 80;

/// Longer documents (bytes) are looked through in the background.
#[cfg(not(target_arch = "wasm32"))]
const QUICK: usize = 32 << 10;

/// Whether the mistakes in a document of language `lang`, whose grammar is
/// called `grammar`, are shown.
pub fn checked(lang: &Language, grammar: &str, file: Option<&str>, served: bool) -> bool {
    // Notepad++ takes assembly for R
    if grammar == "r" && file.is_some_and(|f| f.to_ascii_lowercase().ends_with(".s")) {
        return false;
    }
    // nobody has tried an extension's grammar on correct code
    let trust = if lang.name.starts_with("ext:") {
        Trust::Careful
    } else {
        trust(grammar)
    };
    match trust {
        Trust::Full => true,
        Trust::Careful => !served,
        Trust::No => false,
    }
}

/// The mistakes in one document.
#[derive(Default)]
pub struct Errors {
    /// The text they were looked for in last.
    of: Option<TextState>,
    /// The text their places are in: `of`, or one made from it since.
    at: Option<TextState>,
    /// When the text last changed.
    changed: f64,
    found: Vec<SyntaxError>,
    /// `found` for the editor.
    marks: Arc<Vec<Squiggle>>,
    #[cfg(not(target_arch = "wasm32"))]
    making: Option<(TextState, std::sync::mpsc::Receiver<Vec<SyntaxError>>)>,
    /// What had [arrived](crate::syntax_sections::Sections::arrived) when
    /// `found` was made from sections.
    #[cfg(not(target_arch = "wasm32"))]
    arrived: u64,
}

impl Errors {
    /// The mistakes to show in `doc`, whose tree `syntax` has, and the
    /// seconds until it is to be looked through again, if it is.
    pub fn update(
        &mut self,
        syntax: &mut DocSyntax,
        doc: &Document,
        now: f64,
    ) -> (Arc<Vec<Squiggle>>, Option<f64>) {
        #[cfg(not(target_arch = "wasm32"))]
        self.receive(doc);
        self.update_with(doc, now, |errors| {
            syntax.poll();
            // it repaints when the tree is there
            if !syntax.pending() {
                errors.look(syntax, doc);
            }
        })
    }

    /// [`update`](Self::update) for a large document without a tree of all
    /// of it: `sections` finds them.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn update_in_parts(
        &mut self,
        sections: &mut crate::syntax_sections::Sections,
        syntax: &DocSyntax,
        doc: &Document,
        now: f64,
    ) -> (Arc<Vec<Squiggle>>, Option<f64>) {
        self.making = None;
        if self.arrived != sections.arrived() && sections.current() {
            // it may be about the same text, looked through once more
            self.of = None;
        }
        let known = self.update_with(doc, now, |errors| match sections.scan() {
            Some(scan) if sections.current() => {
                errors.arrived = sections.arrived();
                errors.set(scan.errors.to_vec(), doc);
            }
            _ => sections.begin(syntax, doc),
        });
        if known.1.is_none() && sections.wants_more() {
            sections.begin(syntax, doc);
        }
        known
    }

    /// Moves the mistakes along with the text, and has `look` look for them
    /// again when it is time.
    fn update_with(
        &mut self,
        doc: &Document,
        now: f64,
        look: impl FnOnce(&mut Errors),
    ) -> (Arc<Vec<Squiggle>>, Option<f64>) {
        if !self.at.as_ref().is_some_and(|at| doc.is_state(at)) {
            match self.at.as_ref().and_then(|at| doc.change_since(at)) {
                Some(c) => {
                    follow(&mut self.found, &c, doc);
                    self.changed = now;
                }
                // another text: nobody is typing
                None => {
                    self.found.clear();
                    self.of = None;
                }
            }
            self.at = Some(doc.text_state());
            self.mark(doc);
        }
        if self.of.as_ref().is_some_and(|of| doc.is_state(of)) {
            return (self.marks.clone(), None);
        }
        let left = self.changed + REST - now;
        if self.of.is_some() && left > 0.0 {
            return (self.marks.clone(), Some(left));
        }
        look(self);
        (self.marks.clone(), None)
    }

    fn look(&mut self, syntax: &DocSyntax, doc: &Document) {
        #[cfg(not(target_arch = "wasm32"))]
        if doc.len_bytes() >= QUICK {
            if self.making.is_none() {
                self.making = Some((doc.text_state(), syntax.errors_behind()));
            }
            return;
        }
        self.set(syntax.errors(), doc);
    }

    /// Takes what was found in the background.
    #[cfg(not(target_arch = "wasm32"))]
    fn receive(&mut self, doc: &Document) {
        use std::sync::mpsc::TryRecvError;
        let Some((of, done)) = &self.making else {
            return;
        };
        let found = match done.try_recv() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Vec::new(),
        };
        // of an older text it is looked for again
        let fits = doc.is_state(of);
        self.making = None;
        if fits {
            self.set(found, doc);
        }
    }

    fn set(&mut self, found: Vec<SyntaxError>, doc: &Document) {
        self.found = found;
        self.of = Some(doc.text_state());
        self.at = self.of.clone();
        self.mark(doc);
    }

    fn mark(&mut self, doc: &Document) {
        if self.found.is_empty() && self.marks.is_empty() {
            return;
        }
        let marks = self.found.iter().map(|e| Squiggle {
            start: doc.byte_to_pos(e.range.start),
            end: doc.byte_to_pos(e.range.end),
            severity: 1,
            message: e.message(),
            unnecessary: false,
            deprecated: false,
        });
        self.marks = Arc::new(marks.collect());
    }
}

/// Moves mistakes along with a change that made the text of `doc`. One that
/// it touches, or comes right after, is gone: it may be what was just put
/// right (the `2` typed into `a = ;`).
fn follow(found: &mut Vec<SyntaxError>, c: &Change, doc: &Document) {
    found.retain_mut(|e| {
        if e.range.end < c.start {
            // what is before the change is where it was
            let near = c.start - e.range.end <= NEAR;
            let mut between = doc.rope().chunks_in_range(e.range.end..c.start);
            return !near || !between.all(|t| t.trim().is_empty());
        }
        if e.range.start <= c.old_end {
            return false;
        }
        e.range = c.offset_now(e.range.start)..c.offset_now(e.range.end);
        true
    });
}

/// Which of `marks` are on a line of an error in `reported`: their indices.
fn known<'a>(
    marks: &[Squiggle],
    reported: impl Iterator<Item = &'a Squiggle>,
    doc: &Document,
) -> Vec<usize> {
    if marks.is_empty() {
        return Vec::new();
    }
    // by their starts, each with the furthest end so far
    let mut errors: Vec<(usize, usize)> = reported
        .filter(|s| s.severity == 1)
        .map(|s| (s.start, s.end))
        .collect();
    errors.sort_unstable();
    let mut furthest = 0;
    for e in &mut errors {
        furthest = furthest.max(e.1);
        e.1 = furthest;
    }
    let last = doc.len_chars();
    let on_its_line = |m: &Squiggle| {
        let line = doc.line_of(m.start.min(last));
        let before = errors.partition_point(|e| e.0 <= doc.line_end(line));
        before > 0 && errors[before - 1].1 >= doc.line_start(line)
    };
    (0..marks.len())
        .filter(|i| on_its_line(&marks[*i]))
        .collect()
}

/// Every frame, before tab `index` is drawn with the document of tab
/// `doc_index`.
pub fn prepare(
    app: &mut App,
    ctx: &egui::Context,
    index: usize,
    doc_index: usize,
    language: &'static Language,
) {
    let page = app.dialogs.preference_page("Highlighting");
    let on = crate::settings_json::for_tab(app, doc_index, language)
        .syntax_errors
        .unwrap_or_else(|| page.checked(SETTING));
    let (all, again) = if on {
        let tab = &app.tabs[doc_index];
        let served = crate::lsp::server_running(app, tab.id) || crate::lsp::resting(app, tab.id);
        let now = ctx.input(|i| i.time);
        app.syntax.errors(tab.id, language, &tab.doc, served, now)
    } else {
        Default::default()
    };
    if let Some(left) = again {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left + 0.01));
    }
    let notebook = (!all.is_empty())
        .then(|| crate::repl::fields::known(app, doc_index))
        .flatten();
    let doc = &app.tabs[doc_index].doc;
    // (the errors of tasks are in the view that is drawn)
    let server = app.tabs[doc_index].view.lsp.squiggles.iter();
    let reported = server.chain(app.tabs[index].view.lsp.build.shown());
    let mut hidden = known(&all, reported, doc);
    if let Some(n) = notebook {
        // `%matplotlib inline` is right in a notebook
        let last = doc.len_chars();
        let magic = |i: &usize| n.is_magic(doc.line_of(all[*i].start.min(last)));
        hidden.extend((0..all.len()).filter(magic));
        hidden.sort_unstable();
        hidden.dedup();
    }
    app.tabs[index].view.lsp.syntax = crate::lsp_ui::SyntaxMarks { all, hidden };
}
