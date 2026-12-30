//! Preferences > Highlighting > Deceptive Characters: marks what makes a
//! text look like something it is not (see [`nex_core::deceptive`]).
//! Characters that show as nothing get a red bar where they are, letters
//! that only look like Latin ones a box, and the tooltip and the context
//! menu say what each of them is. As one may be far from the lines on
//! screen, a bar at the bottom of the window says that the document has
//! some.
//!
//! Typing never waits for this. While keys come in, the marks move along
//! with the text; it is looked through again once it rests ([`REST`]), on a
//! background thread when it is long.
//!
//! Files that are no text are left alone, by their name ([`is_other_file`])
//! or by what is in them (`nex_core::deceptive::scan`).
//!
//! While this is on, a line is also shown in the order it is written in,
//! whatever such characters say, if it has nothing to be shown from right
//! to left ([`crate::bidi::show_true_order`]).

use crate::app::App;
use egui::{pos2, Color32, Rect, Stroke};
use nex_core::deceptive::{self, Kind, Report};
use nex_core::{Change, Document, Language, TextState};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

/// The check box on the Highlighting page.
pub const SETTING: &str = "IDC_CHECK_DECEPTIVECHARS";

/// Seconds without a change after which the text is looked through, or this
/// many times as long as it takes, if that is longer.
const REST: f64 = 0.5;
const REST_TIMES: f64 = 20.0;

/// Longer documents (bytes) are looked through in the background.
const QUICK: usize = 32 << 10;

/// The web app has no threads: there, longer ones are not looked through.
#[cfg(target_arch = "wasm32")]
const LONGEST: usize = 4 << 20;

/// One of them in the text of a view: a char range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

/// What a view shows.
#[derive(Debug, Clone, Default)]
pub struct DeceptiveView {
    /// In the order of the text (set every frame).
    pub marks: Arc<Vec<Mark>>,
    /// The one right-clicked, and its text.
    pub context: Option<(Mark, String)>,
}

impl DeceptiveView {
    /// The ones at `pos`: on either side, as some take no room.
    fn at(&self, pos: usize) -> impl Iterator<Item = &Mark> {
        // (they do not overlap)
        let from = self.marks.partition_point(|m| m.end < pos);
        self.marks[from..]
            .iter()
            .take_while(move |m| m.start <= pos)
    }

    pub fn mark_at(&self, doc: &Document, pos: usize) -> Option<(Mark, String)> {
        let m = self.at(pos).max_by_key(|m| m.end > pos)?;
        Some((*m, doc.slice(m.start, m.end)))
    }

    pub fn tooltip(&self, doc: &Document, pos: usize) -> Option<String> {
        let all: Vec<String> = self
            .at(pos)
            .map(|m| deceptive::explain(&doc.slice(m.start, m.end), m.kind))
            .collect();
        (!all.is_empty()).then(|| all.join("\n\n"))
    }
}

pub fn colour(kind: Kind) -> Color32 {
    crate::lsp_ui::severity_color(match kind {
        Kind::Order | Kind::Invisible => 1,
        Kind::LookAlike => 2,
    })
}

// ---- finding them --------------------------------------------------------

/// A search on a background thread.
#[cfg(not(target_arch = "wasm32"))]
struct Making {
    of: TextState,
    stop: Arc<std::sync::atomic::AtomicBool>,
    done: std::sync::mpsc::Receiver<(Report, f64)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Making {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// What there is in one document.
#[derive(Default)]
struct Watch {
    /// The text it was looked for in last, and whether as code.
    of: Option<(TextState, bool)>,
    /// The text the places are in: `of`, or one made from it since.
    at: Option<TextState>,
    /// When the text last changed.
    changed: f64,
    /// Seconds the last search took.
    took: f64,
    report: Report,
    marks: Arc<Vec<Mark>>,
    /// How many of each kind there were when the bar was sent away.
    hidden: Option<[usize; 3]>,
    #[cfg(not(target_arch = "wasm32"))]
    making: Option<Making>,
}

impl Watch {
    fn update(&mut self, ctx: &egui::Context, doc: &Document, code: bool, now: f64) {
        #[cfg(not(target_arch = "wasm32"))]
        self.receive(doc, code);
        if !self.at.as_ref().is_some_and(|at| doc.is_state(at)) {
            match self.at.as_ref().and_then(|at| doc.change_since(at)) {
                Some(c) => {
                    follow(&mut self.report, &c);
                    self.changed = now;
                }
                // another text: nobody is typing
                None => {
                    self.report = Report::default();
                    self.of = None;
                }
            }
            self.at = Some(doc.text_state());
            self.mark(doc);
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.making = None;
            }
        }
        if let Some((of, as_code)) = &self.of {
            if *as_code == code && doc.is_state(of) {
                return;
            }
            let left = self.changed + REST.max(self.took * REST_TIMES) - now;
            if *as_code == code && left > 0.0 {
                let wait = std::time::Duration::from_secs_f64(left + 0.01);
                ctx.request_repaint_after(wait);
                return;
            }
        }
        self.look(ctx, doc, code);
    }

    fn look(&mut self, ctx: &egui::Context, doc: &Document, code: bool) {
        #[cfg(target_arch = "wasm32")]
        if doc.len_bytes() > LONGEST {
            self.set(Report::default(), doc, code);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if doc.len_bytes() > QUICK {
            if self.making.is_some() {
                return;
            }
            let (send, done) = std::sync::mpsc::channel();
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            self.making = Some(Making {
                of: doc.text_state(),
                stop: stop.clone(),
                done,
            });
            let (rope, ctx, viewport) = (doc.rope().clone(), ctx.clone(), ctx.viewport_id());
            crate::workers::run(move || {
                let began = std::time::Instant::now();
                let stopped = || stop.load(std::sync::atomic::Ordering::Relaxed);
                if let Some(report) = deceptive::scan(|| rope.chunks(), code, stopped) {
                    let _ = send.send((report, began.elapsed().as_secs_f64()));
                    ctx.request_repaint_of(viewport);
                }
            });
            return;
        }
        let _ = (ctx, QUICK);
        let report = deceptive::scan(|| doc.rope().chunks(), code, || false);
        self.set(report.unwrap_or_default(), doc, code);
    }

    /// Takes what was found in the background.
    #[cfg(not(target_arch = "wasm32"))]
    fn receive(&mut self, doc: &Document, code: bool) {
        use std::sync::mpsc::TryRecvError;
        let Some(making) = &self.making else { return };
        let (report, took) = match making.done.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Default::default(),
        };
        // of an older text it is looked for again
        let fits = doc.is_state(&making.of);
        self.making = None;
        if fits {
            self.took = took;
            self.set(report, doc, code);
        }
    }

    fn set(&mut self, report: Report, doc: &Document, code: bool) {
        self.report = report;
        let state = doc.text_state();
        self.of = Some((state.clone(), code));
        self.at = Some(state);
        self.mark(doc);
    }

    fn mark(&mut self, doc: &Document) {
        if self.report.found.is_empty() && self.marks.is_empty() {
            return;
        }
        let marks = self.report.found.iter().map(|f| Mark {
            start: doc.byte_to_pos(f.range.start),
            end: doc.byte_to_pos(f.range.end),
            kind: f.kind,
        });
        self.marks = Arc::new(marks.collect());
    }

    fn counts(&self) -> [usize; 3] {
        let mut counts = [0; 3];
        for m in self.marks.iter() {
            counts[m.kind as usize] += 1;
        }
        counts
    }
}

/// Moves what was found along with a change of the text. What the change
/// touches is gone until the text is looked through again.
fn follow(report: &mut Report, c: &Change) {
    report.found.retain_mut(|f| {
        if f.range.end <= c.start {
            return true;
        }
        if f.range.start < c.old_end || f.range.start < c.start {
            return false;
        }
        let moved = |at: usize| at - c.old_end + c.new_end;
        f.range = moved(f.range.start)..moved(f.range.end);
        true
    });
}

/// What is known of the open documents, by their tabs.
#[derive(Default)]
pub struct State {
    watches: HashMap<u64, Watch>,
}

/// Whether the name of a document says that it is no text, or its first
/// characters if the name says nothing.
fn is_other_file(tab: &crate::app::Tab, language: &Language) -> bool {
    const PDF: &str = "%PDF-";
    let doc = &tab.doc;
    let extension = tab.kind_path().extension();
    extension.is_some_and(|e| deceptive::is_other_file(&e.to_string_lossy()))
        || language.name == "normal"
            && doc.len_chars() > PDF.len()
            && doc.slice(0, PDF.len()) == PDF
}

/// Every frame, before tab `index` is drawn with the document of tab
/// `doc_index`. `large`: only the text itself is wanted of it (Preferences >
/// Performance).
pub fn prepare(
    app: &mut App,
    ctx: &egui::Context,
    index: usize,
    doc_index: usize,
    language: &'static Language,
    large: bool,
) {
    let on = crate::settings_json::for_tab(app, doc_index, language)
        .deceptive_characters
        .unwrap_or_else(|| {
            let page = app.dialogs.preference_page("Highlighting");
            page.checked(SETTING)
        });
    let tab = &app.tabs[doc_index];
    if !on || large || tab.doc.is_outside() || is_other_file(tab, language) {
        app.deceptive.watches.remove(&tab.id);
        app.tabs[index].view.deceptive = DeceptiveView::default();
        return;
    }
    let code = language.name.starts_with("udl:") || !crate::spell::is_prose(language);
    let watch = app.deceptive.watches.entry(tab.id).or_default();
    watch.update(ctx, &tab.doc, code, ctx.input(|i| i.time));
    let marks = watch.marks.clone();
    app.tabs[index].view.deceptive.marks = marks;
}

// ---- drawing -------------------------------------------------------------

/// Marks what is on rows `rows`. `elsewhere`: the stretches (left, right,
/// bottom) of a range that is not on the grid of the rows.
#[allow(clippy::too_many_arguments)]
pub fn paint(
    painter: &egui::Painter,
    doc: &Document,
    lay: &crate::wrap::Layout,
    view: &DeceptiveView,
    tab: usize,
    rows: Range<usize>,
    x_at: impl Fn(usize, usize) -> f32,
    row_top: impl Fn(usize) -> f32,
    elsewhere: impl Fn((usize, usize)) -> Option<Vec<(f32, f32, f32)>>,
) {
    // Drawn at once at most: more on the same screen can't be told apart.
    const MOST: usize = 500;
    let last = rows.end.saturating_sub(1).max(rows.start);
    let from = doc.line_start(lay.line_of_row(rows.start).0);
    let to = doc.line_full_end(lay.line_of_row(last).0);
    let height = row_top(1) - row_top(0);
    let first = view.marks.partition_point(|m| m.end < from);
    let seen = view.marks[first..].iter().take_while(|m| m.start <= to);
    for m in seen.take(MOST) {
        let text = doc.slice(m.start, m.end);
        let no_room = text.chars().all(|c| crate::editor::char_cols(c) == 0);
        let range = (m.start, m.end);
        let at: Vec<(f32, f32, f32)> = elsewhere(range).unwrap_or_else(|| {
            crate::lsp_ui::row_spans(doc, lay, range, tab, rows.clone())
                .into_iter()
                .map(|(r, a, b)| (x_at(r, a), x_at(r, b), row_top(r) + height))
                .collect()
        });
        let colour = colour(m.kind);
        for (x0, x1, bottom) in at {
            let top = bottom - height;
            if no_room {
                // a bar with a head, between the characters beside it
                painter.vline(x0, top + 1.0..=bottom - 1.0, Stroke::new(2.0, colour));
                let head = vec![
                    pos2(x0 - 4.0, top),
                    pos2(x0 + 4.0, top),
                    pos2(x0, top + 5.0),
                ];
                let shape = egui::Shape::convex_polygon(head, colour, Stroke::NONE);
                painter.add(shape);
            } else {
                let r = Rect::from_min_max(pos2(x0, top + 1.0), pos2(x1, bottom - 1.0));
                painter.rect(
                    r,
                    2.0,
                    colour.gamma_multiply(0.2),
                    Stroke::new(1.5, colour),
                    egui::StrokeKind::Middle,
                );
            }
        }
    }
}

// ---- putting them right --------------------------------------------------

/// The entry of the context menu on one of them. Whether it was chosen.
pub fn context_items(ui: &mut egui::Ui, (mark, text): &(Mark, String), read_only: bool) -> bool {
    ui.scope(|ui| {
        ui.set_max_width(360.0);
        let why = deceptive::explain(text, mark.kind);
        ui.add(egui::Label::new(egui::RichText::new(why).weak()).wrap());
    });
    let label = match mark.kind {
        Kind::LookAlike => crate::said!("Replace with \"{}\"", deceptive::plain(text, mark.kind)),
        _ if mark.end - mark.start == 1 => "Delete Hidden Character".to_string(),
        _ => format!("Delete {} Hidden Characters", mark.end - mark.start),
    };
    let button = egui::Button::new(egui::RichText::new(label).strong());
    let chosen = ui.add_enabled(!read_only, button).clicked();
    if chosen {
        ui.close();
    }
    ui.separator();
    chosen
}

/// Writes what it looks like instead of `mark`, or nothing for what shows
/// as nothing.
pub fn put_right(doc: &mut Document, (mark, text): &(Mark, String)) {
    // the text may have changed since the menu opened
    if mark.end <= doc.len_chars() && doc.slice(mark.start, mark.end) == *text {
        doc.begin_undo_group();
        doc.replace_range(mark.start, mark.end, &deceptive::plain(text, mark.kind));
        doc.end_undo_group();
    }
}

fn put_all_right(doc: &mut Document, marks: &[Mark]) {
    let caret = doc.sel.caret;
    let mut back = 0;
    doc.begin_undo_group();
    for m in marks.iter().rev() {
        let text = doc.slice(m.start, m.end);
        let plain = deceptive::plain(&text, m.kind);
        if m.start < caret {
            back += (m.end.min(caret) - m.start).saturating_sub(plain.chars().count());
        }
        doc.replace_range(m.start, m.end, &plain);
    }
    doc.set_caret(caret.saturating_sub(back).min(doc.len_chars()), false);
    doc.end_undo_group();
}

// ---- the bar -------------------------------------------------------------

enum Answer {
    Next,
    FixAll,
    NotNow,
}

/// "4 that change the order of the text, 2 invisible and 1 look-alike".
fn summary(counts: [usize; 3], more: bool) -> String {
    let names = [
        "that change the order of the text",
        "invisible",
        "that look like Latin ones",
    ];
    let mut parts: Vec<String> = counts
        .iter()
        .zip(names)
        .filter(|(n, _)| **n > 0)
        .map(|(n, name)| {
            let plus = if more && *n >= deceptive::MOST {
                "+"
            } else {
                ""
            };
            let name = match (*n, name) {
                (1, "that change the order of the text") => "that changes the order of the text",
                (1, "that look like Latin ones") => "that looks like a Latin one",
                _ => name,
            };
            format!("{n}{plus} {name}")
        })
        .collect();
    let last = parts.pop().unwrap_or_default();
    match parts.is_empty() {
        true => last,
        false => crate::said!("{} and {last}", parts.join(", ")),
    }
}

/// Once a frame, after the documents were drawn. `above`: the height of
/// another bar in the same place. Returns the room this one takes.
pub fn frame(app: &mut App, ctx: &egui::Context, above: f32) -> f32 {
    let page = app.dialogs.preference_page("Highlighting");
    crate::bidi::show_true_order(page.checked(SETTING));
    if app.deceptive.watches.len() > app.tabs.len() {
        let open: std::collections::HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
        app.deceptive.watches.retain(|id, _| open.contains(id));
    }
    let index = app.active.min(app.tabs.len() - 1);
    let doc_index = crate::views::document_index(app, index);
    let id = app.tabs[doc_index].id;
    // (a view that is no text shows none)
    let shown = !app.tabs[index].view.deceptive.marks.is_empty()
        && app.tabs[index].view.text_rect.is_some()
        && !app.modes.bare();
    let Some(watch) = app.deceptive.watches.get_mut(&id).filter(|_| shown) else {
        return 0.0;
    };
    let counts = watch.counts();
    // new ones are news
    let known = |old: [usize; 3]| counts.iter().zip(old).all(|(n, old)| *n <= old);
    if counts == [0; 3] || watch.hidden.is_some_and(known) {
        return 0.0;
    }
    let marks = watch.marks.clone();
    let editor = egui::Id::unique(("editor", app.tabs[index].id));
    let read_only = app.tabs[index].view.read_only;
    let text = summary(counts, watch.report.more);
    let (answer, height) = bar(ctx, &app.theme, &text, read_only, above);
    match answer {
        None => return height,
        Some(Answer::NotNow) => watch.hidden = Some(counts),
        Some(Answer::Next) => {
            let doc = &mut app.tabs[doc_index].doc;
            let (start, end) = (doc.sel.start(), doc.sel.end());
            let next = marks
                .iter()
                .find(|m| m.start >= end && (m.start, m.end) != (start, end))
                .or(marks.first());
            if let Some(m) = next {
                doc.select(m.start, m.end);
                app.tabs[index].view.reveal_caret = true;
            }
        }
        Some(Answer::FixAll) => put_all_right(&mut app.tabs[doc_index].doc, &marks),
    }
    // the keyboard goes on in the text: Undo, or typing over what is selected
    ctx.memory_mut(|m| m.request_focus(editor));
    ctx.request_repaint();
    height
}

fn bar(
    ctx: &egui::Context,
    t: &crate::theme::Theme,
    summary: &str,
    read_only: bool,
    above: f32,
) -> (Option<Answer>, f32) {
    let mut answer = None;
    let shown = egui::Area::new(egui::Id::unique("deceptive_bar"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-24.0, -40.0 - above))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(t.dialog_bg)
                .stroke(Stroke::new(1.5, colour(Kind::Order)))
                .show(ui, |ui| {
                    ui.visuals_mut().override_text_color = Some(t.text);
                    ui.horizontal(|ui| {
                        ui.label(crate::said!("Deceptive characters: {summary}"))
                            .on_hover_text(
                                "This text may not be what it looks like. Rest the mouse on a \
                                 mark to see what is there.",
                            );
                        if ui.button("Show Next").clicked() {
                            answer = Some(Answer::Next);
                        }
                        let fix = ui
                            .add_enabled(!read_only, egui::Button::new("Fix All"))
                            .on_hover_text(
                                "Delete the hidden characters, and write Latin letters for those \
                                 that look like them. Undo takes it back.",
                            );
                        if fix.clicked() {
                            answer = Some(Answer::FixAll);
                        }
                        if ui.button("Not Now").clicked() {
                            answer = Some(Answer::NotNow);
                        }
                    });
                });
        });
    (answer, shown.response.rect.height() + 8.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_words() {
        assert_eq!(summary([0, 1, 0], false), "1 invisible");
        assert_eq!(
            summary([1, 0, 1], false),
            "1 that changes the order of the text and 1 that looks like a Latin one"
        );
        assert_eq!(
            summary([4, 1000, 2], true),
            "4 that change the order of the text, 1000+ invisible and 2 that look like Latin ones"
        );
    }

    #[test]
    fn all_put_right_in_one_step() {
        let text = "is\u{200B}Admin = \"\u{0430}dmin\u{202E}\"\n";
        let mut doc = Document::from_text(text);
        doc.set_caret(text.chars().count() - 1, false);
        let report = deceptive::scan(|| doc.rope().chunks(), true, || false).unwrap();
        let mut watch = Watch::default();
        watch.set(report, &doc, true);
        assert_eq!(watch.counts(), [1, 1, 1]);
        put_all_right(&mut doc, &watch.marks);
        assert_eq!(doc.text(), "isAdmin = \"admin\"\n");
        assert_eq!(doc.sel.caret, doc.len_chars() - 1);
        doc.undo();
        assert_eq!(doc.text(), text);
    }
}
