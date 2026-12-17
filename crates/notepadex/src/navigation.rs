//! Beyond Notepad++: Go Back / Go Forward through the places the caret
//! jumped from (Alt+Left / Alt+Right, as in VS Code and Zed), and Add
//! Cursor Above / Below (Ctrl+Alt+Up / Ctrl+Alt+Down).
//!
//! The history is kept by watching the caret after every frame rather than
//! by hooking each command: going to another document (Go to Definition,
//! a search result, the Document List, opening a file) or moving the caret
//! [`JUMP_LINES`] lines or more at once (Find Next, Go To, a bookmark, a
//! click far away, Ctrl+End) records where it was. Moving with the arrow
//! and page keys, or typing, records nothing.
//!
//! Notepad++ binds none of these keys: Alt+Left/Right and Ctrl+Alt+Up/Down
//! are free in its shortcuts.xml and Scintilla's key map. The Shortcut
//! Mapper lists the four commands with the other ones beyond Notepad++.

use crate::app::App;
use crate::editor::{line_col, pos_at_col, ViewState};
use egui::{Key, KeyboardShortcut, Modifiers};
use nex_core::{Document, Selection};

pub const CMD_GO_BACK: i32 = 903_100;
pub const CMD_GO_FORWARD: i32 = 903_101;
pub const CMD_CURSOR_ABOVE: i32 = 903_102;
pub const CMD_CURSOR_BELOW: i32 = 903_103;

/// A caret move of this many lines or more is a jump.
pub const JUMP_LINES: usize = 10;
/// The most places kept each way.
const LIMIT: usize = 50;

pub fn handles(id: i32) -> bool {
    (CMD_GO_BACK..=CMD_CURSOR_BELOW).contains(&id)
}

pub fn palette_entries() -> Vec<(String, i32)> {
    vec![
        ("Go: Go Back".to_string(), CMD_GO_BACK),
        ("Go: Go Forward".to_string(), CMD_GO_FORWARD),
        ("Selection: Add Cursor Above".to_string(), CMD_CURSOR_ABOVE),
        ("Selection: Add Cursor Below".to_string(), CMD_CURSOR_BELOW),
    ]
}

pub fn default_key(id: i32) -> Option<KeyboardShortcut> {
    let k = |m, key| Some(KeyboardShortcut::new(m, key));
    match id {
        CMD_GO_BACK => k(Modifiers::ALT, Key::ArrowLeft),
        CMD_GO_FORWARD => k(Modifiers::ALT, Key::ArrowRight),
        CMD_CURSOR_ABOVE => k(Modifiers::CTRL | Modifiers::ALT, Key::ArrowUp),
        CMD_CURSOR_BELOW => k(Modifiers::CTRL | Modifiers::ALT, Key::ArrowDown),
        _ => None,
    }
}

/// A place in a document: its tab and the caret's position and line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub tab: u64,
    pub pos: usize,
    pub line: usize,
}

impl Place {
    fn near(&self, other: &Place) -> bool {
        self.tab == other.tab && self.line.abs_diff(other.line) < JUMP_LINES
    }
}

/// The places to go back and forward to.
#[derive(Default)]
pub struct History {
    back: Vec<Place>,
    forward: Vec<Place>,
    /// Where the caret was after the last frame.
    last: Option<Place>,
    /// Add Cursor Above/Below: the column the carets go in, kept while
    /// the main caret is the one the command added (tab and caret).
    column: Option<(u64, usize, usize)>,
}

impl History {
    /// The caret is at `now`. When it jumped there from where it was last
    /// seen (another document, or far away), that place is recorded.
    /// `stepping` is true when an arrow or page key moved it this frame.
    pub fn observe(&mut self, now: Place, stepping: bool) {
        if let Some(last) = self.last {
            if !stepping && !last.near(&now) {
                self.record(last);
            }
        }
        self.last = Some(now);
    }

    fn record(&mut self, place: Place) {
        // a place near the last one recorded takes its place
        if let Some(top) = self.back.last_mut() {
            if top.near(&place) {
                *top = place;
                self.forward.clear();
                return;
            }
        }
        self.back.push(place);
        if self.back.len() > LIMIT {
            self.back.remove(0);
        }
        self.forward.clear();
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// The place to go to from `now`, back or forward, skipping places
    /// whose document is gone (`exists`) and the place the caret is at.
    /// `now` goes on the other list.
    pub fn step(
        &mut self,
        now: Place,
        forward: bool,
        exists: impl Fn(u64) -> bool,
    ) -> Option<Place> {
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        while let Some(place) = from.pop() {
            if !exists(place.tab) || place.near(&now) && place.line == now.line {
                continue;
            }
            to.push(now);
            if to.len() > LIMIT {
                to.remove(0);
            }
            // the move there is not a jump to record
            self.last = Some(place);
            return Some(place);
        }
        None
    }
}

/// Where the caret of the active document is.
fn here(app: &mut App) -> Option<Place> {
    if app.tabs.is_empty() {
        return None;
    }
    let tab = app.tab();
    let pos = tab.doc.sel.caret;
    Some(Place {
        tab: tab.id,
        pos,
        line: tab.doc.line_of(pos),
    })
}

/// After each frame: records a jump of the caret.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let Some(now) = here(app) else {
        return;
    };
    let stepping = ctx.input(|i| {
        i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key {
                    key: Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown,
                    pressed: true,
                    ..
                }
            )
        })
    });
    app.nav.observe(now, stepping);
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_GO_BACK | CMD_GO_FORWARD => {
            let Some(now) = here(app) else { return };
            let ids: Vec<u64> = app.tabs.iter().map(|t| t.id).collect();
            let Some(place) = app
                .nav
                .step(now, id == CMD_GO_FORWARD, |t| ids.contains(&t))
            else {
                return;
            };
            let Some(index) = app.tabs.iter().position(|t| t.id == place.tab) else {
                return;
            };
            if index != app.active {
                app.activate(index);
            }
            let tab = &mut app.tabs[index];
            let pos = place.pos.min(tab.doc.len_chars());
            let line = tab.doc.line_of(pos);
            tab.view.ensure_visible(&mut tab.doc, line);
            tab.doc.set_caret(pos, false);
            tab.view.rect = None;
            tab.view.desired_col = None;
            tab.view.reveal_caret = true;
            tab.view.focus = true;
            app.nav.last = here(app);
        }
        CMD_CURSOR_ABOVE | CMD_CURSOR_BELOW => {
            let tab_width = crate::lang_prefs::active_indent(app).size.max(1);
            let memory = app.nav.column;
            let tab = app.tab();
            let column = memory
                .filter(|(t, caret, _)| *t == tab.id && *caret == tab.doc.sel.caret)
                .map(|(_, _, col)| col);
            if let Some(col) = add_cursor(
                &mut tab.doc,
                &mut tab.view,
                id == CMD_CURSOR_BELOW,
                column,
                tab_width,
            ) {
                let remember = (tab.id, tab.doc.sel.caret, col);
                app.nav.column = Some(remember);
            }
        }
        _ => {}
    }
    ctx.request_repaint();
}

/// Adds a caret on the line under the lowest caret (`below`) or over the
/// highest one, at `column` or the main caret's column, skipping hidden
/// lines. The new caret becomes the main one. Returns the column used, or
/// None at the first or last line.
pub fn add_cursor(
    doc: &mut Document,
    view: &mut ViewState,
    below: bool,
    column: Option<usize>,
    tab: usize,
) -> Option<usize> {
    let col = column.unwrap_or_else(|| line_col(doc, doc.sel.caret, tab).1);
    let lines: Vec<usize> = doc
        .selections()
        .iter()
        .map(|s| doc.line_of(s.caret))
        .collect();
    let hidden = view.hidden_lines(doc);
    let is_hidden = |l: usize| hidden.get(l).copied().unwrap_or(false);
    let last = doc.len_lines().saturating_sub(1);
    let mut line = if below {
        *lines.iter().max()?
    } else {
        *lines.iter().min()?
    };
    loop {
        if below {
            if line >= last {
                return None;
            }
            line += 1;
        } else {
            if line == 0 {
                return None;
            }
            line -= 1;
        }
        if !is_hidden(line) {
            break;
        }
    }
    let pos = pos_at_col(doc, line, col, tab);
    // a column selection goes on as a multiple selection
    view.rect = None;
    doc.add_selection(Selection {
        anchor: pos,
        caret: pos,
    });
    view.desired_col = None;
    view.reveal_caret = true;
    Some(col)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(tab: u64, line: usize) -> Place {
        Place {
            tab,
            pos: line * 10,
            line,
        }
    }

    #[test]
    fn small_moves_and_steps_are_not_jumps() {
        let mut h = History::default();
        h.observe(at(1, 0), false);
        h.observe(at(1, 5), false);
        h.observe(at(1, 40), true); // Page Down
        assert!(!h.can_go_back());
        h.observe(at(1, 100), false); // Ctrl+End
        assert_eq!(h.back, vec![at(1, 40)]);
        h.observe(at(2, 3), false); // another document
        assert_eq!(h.back, vec![at(1, 40), at(1, 100)]);
    }

    #[test]
    fn back_and_forward() {
        let mut h = History::default();
        h.observe(at(1, 0), false);
        h.observe(at(1, 50), false);
        h.observe(at(2, 7), false);
        let all = |_| true;
        assert_eq!(h.step(at(2, 7), false, all), Some(at(1, 50)));
        // the move back is not recorded as a jump
        h.observe(at(1, 50), false);
        assert_eq!(h.step(at(1, 50), false, all), Some(at(1, 0)));
        h.observe(at(1, 0), false);
        assert!(!h.can_go_back());
        assert_eq!(h.step(at(1, 0), true, all), Some(at(1, 50)));
        assert_eq!(h.step(at(1, 50), true, all), Some(at(2, 7)));
        assert!(!h.can_go_forward());
        // a new jump drops the places ahead
        h.step(at(2, 7), false, all);
        h.observe(at(1, 50), false);
        h.observe(at(1, 90), false);
        assert!(!h.can_go_forward());
    }

    #[test]
    fn closed_documents_are_skipped() {
        let mut h = History::default();
        h.observe(at(1, 0), false);
        h.observe(at(2, 0), false);
        h.observe(at(3, 0), false);
        assert_eq!(h.step(at(3, 0), false, |t| t != 2), Some(at(1, 0)));
    }

    #[test]
    fn history_is_bounded() {
        let mut h = History::default();
        for i in 0..200 {
            h.observe(at(1, i * 100), false);
        }
        assert_eq!(h.back.len(), LIMIT);
    }

    #[test]
    fn cursors_above_and_below() {
        let mut doc = Document::new();
        doc.set_text("abcdef\nab\nabcdef\nabcdef");
        let mut view = ViewState::default();
        doc.set_caret(doc.line_start(0) + 4, false);
        // through the short line, the column is kept
        let col = add_cursor(&mut doc, &mut view, true, None, 4).unwrap();
        assert_eq!(col, 4);
        assert_eq!(doc.sel.caret, doc.line_end(1));
        add_cursor(&mut doc, &mut view, true, Some(col), 4).unwrap();
        assert_eq!(doc.sel.caret, doc.line_start(2) + 4);
        add_cursor(&mut doc, &mut view, true, Some(col), 4).unwrap();
        assert_eq!(doc.selections().len(), 4);
        // nothing under the last line
        assert_eq!(add_cursor(&mut doc, &mut view, true, Some(col), 4), None);
        assert_eq!(add_cursor(&mut doc, &mut view, false, Some(col), 4), None);
        // typing goes to every caret
        crate::editor::type_multi(&mut doc, &mut view, "X", 4);
        assert_eq!(doc.text(), "abcdXef\nabX\nabcdXef\nabcdXef");
    }

    #[test]
    fn cursor_above_starts_from_the_highest() {
        let mut doc = Document::new();
        doc.set_text("one\ntwo\nthree");
        let mut view = ViewState::default();
        doc.set_caret(doc.line_start(2) + 1, false);
        add_cursor(&mut doc, &mut view, false, None, 4).unwrap();
        add_cursor(&mut doc, &mut view, false, Some(1), 4).unwrap();
        let lines: Vec<usize> = doc
            .selections_in_order()
            .iter()
            .map(|s| doc.line_of(s.caret))
            .collect();
        assert_eq!(lines, vec![0, 1, 2]);
    }

    #[test]
    fn keys_are_free_in_notepad_plus_plus() {
        let all = crate::shortcuts::menu_commands();
        for id in [
            CMD_GO_BACK,
            CMD_GO_FORWARD,
            CMD_CURSOR_ABOVE,
            CMD_CURSOR_BELOW,
        ] {
            let key = default_key(id).unwrap();
            let (_, listed, _) = all.iter().find(|c| c.0 == id).expect("in the mapper");
            assert_eq!(*listed, Some(key));
            // no other command has the key by default
            assert!(!all.iter().any(|c| c.0 != id && c.1 == Some(key)));
        }
    }
}
