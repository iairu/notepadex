//! Putting a snippet in, and going through its places.

use crate::editor::ViewState;
use crate::lsp_ui::{CompletionEntry, CompletionList};
use crate::typing::Indent;
use nex_core::snippet::{Stop, Style, Template};
use nex_core::{Document, Selection, TextState};
use std::ops::Range;

/// The places of a snippet that is being filled in. They follow the text:
/// what is typed in the current place is a part of it.
#[derive(Debug, Clone)]
pub struct Session {
    /// The document's text the places are for.
    at: TextState,
    /// Bytes of the document. A place whose text was deleted with the one
    /// it is in is gone.
    stops: Vec<Option<Stop>>,
    /// The numbers in the order they are visited, 0 the last.
    order: Vec<u32>,
    current: usize,
}

impl Session {
    fn number(&self) -> u32 {
        self.order[self.current]
    }

    fn is_in(&self, mut i: usize, ancestor: usize) -> bool {
        while let Some(p) = self.stops[i].as_ref().and_then(|s| s.parent) {
            if p == ancestor {
                return true;
            }
            i = p;
        }
        false
    }

    /// Takes an edit in: `old` bytes became `len` bytes. False when it went
    /// over the edge of a place: the snippet is no more what it was.
    fn edit(&mut self, old: Range<usize>, len: usize) -> bool {
        let number = self.number();
        let holds = |s: &Stop| s.start <= old.start && old.end <= s.end;
        // the place typed in: the innermost of the current ones
        let active = (0..self.stops.len()).rev().find(|&i| {
            let s = self.stops[i].as_ref();
            s.is_some_and(|s| s.number == number && holds(s))
        });
        for i in 0..self.stops.len() {
            let Some(s) = &self.stops[i] else { continue };
            let around = Some(i) == active || active.is_some_and(|a| self.is_in(a, i));
            let within = active.is_some_and(|a| self.is_in(i, a));
            let strictly = s.start < old.start && old.end < s.end;
            let (start, end) = (s.start, s.end);
            let moved = |p: usize| p - old.len() + len;
            let new = if around || strictly && !within {
                Some((start, moved(end)))
            } else if within && old.start <= start && end <= old.end && !old.is_empty() {
                None
            } else if old.start >= end && !(old.is_empty() && old.start == start) {
                Some((start, end))
            } else if old.end <= start {
                // an empty place where the current one ends: it stays
                // behind when it comes first
                let before = old.end == start && active.is_some_and(|a| i < a);
                match before {
                    true => Some((start, end)),
                    false => Some((moved(start), moved(end))),
                }
            } else if within && holds(s) {
                Some((start, moved(end)))
            } else {
                return false;
            };
            match (new, &mut self.stops[i]) {
                (Some((a, b)), Some(s)) => (s.start, s.end) = (a, b),
                (_, s) => *s = None,
            }
        }
        true
    }

    /// Brings the places up to date with the text and the caret. False when
    /// the user is done with the snippet.
    fn follow(&mut self, doc: &Document) -> bool {
        if !doc.is_state(&self.at) {
            let Some(edits) = doc.edits_since(&self.at) else {
                return false;
            };
            // from the last, so that the ones before keep their places
            for (old, new) in edits.into_iter().rev() {
                if !self.edit(old, new.len()) {
                    return false;
                }
            }
            self.at = doc.text_state();
        }
        // in another place by the mouse or the arrows
        let a = doc.char_to_offset(doc.sel.start());
        let b = doc.char_to_offset(doc.sel.end());
        let holding = |n: u32| {
            let mut all = self.stops.iter().flatten().filter(move |s| s.number == n);
            all.any(|s| s.start <= a && b <= s.end)
        };
        if holding(self.number()) {
            return true;
        }
        match self.order.iter().position(|&n| holding(n)) {
            Some(i) => {
                self.current = i;
                true
            }
            None => false,
        }
    }

    /// The places with the current number, in chars.
    fn selections(&self, doc: &Document) -> Vec<Selection> {
        let n = self.number();
        let stops = self.stops.iter().flatten().filter(|s| s.number == n);
        stops
            .map(|s| Selection {
                anchor: doc.offset_to_char(s.start),
                caret: doc.offset_to_char(s.end),
            })
            .collect()
    }

    fn is_last(&self) -> bool {
        self.current + 1 == self.order.len()
    }
}

/// Selects the current place, all of them when it repeats, and lists its
/// choices. The session ends with the last one.
fn go(doc: &mut Document, view: &mut ViewState) {
    let Some(session) = &view.snippets.session else {
        return;
    };
    let mut all = session.selections(doc);
    if all.is_empty() {
        view.snippets.session = None;
        return;
    }
    let main = all.remove(0);
    doc.set_selections(main, all);
    let number = session.number();
    let stop = session.stops.iter().flatten().find(|s| s.number == number);
    let choices = stop.map(|s| s.choices.clone()).unwrap_or_default();
    if choices.len() > 1 {
        let now = doc.slice(main.start(), main.end());
        view.lsp.completion = Some(CompletionList {
            selected: choices.iter().position(|c| *c == now).unwrap_or(0),
            entries: choices
                .into_iter()
                .map(|label| CompletionEntry {
                    label,
                    detail: None,
                    kind: None,
                    styled: None,
                    deprecated: false,
                })
                .collect(),
            word_start: main.start(),
            local: true,
            doc: None,
        });
        view.snippets.choosing = true;
    }
    if view.snippets.session.as_ref().is_some_and(Session::is_last) {
        view.snippets.session = None;
    }
    view.virtual_space = None;
    view.desired_col = None;
    view.reveal_caret = true;
}

/// Tab and Shift+Tab between the places. False when no snippet is being
/// filled in.
pub fn jump(doc: &mut Document, view: &mut ViewState, back: bool) -> bool {
    check(doc, view);
    let Some(session) = &mut view.snippets.session else {
        return false;
    };
    // over the places that are gone
    loop {
        let next = match back {
            true => session.current.checked_sub(1),
            false => Some(session.current + 1),
        };
        match next.filter(|n| *n < session.order.len()) {
            Some(n) => session.current = n,
            // before the first one there is nothing
            None => break,
        }
        if !session.selections(doc).is_empty() {
            break;
        }
    }
    view.lsp.close_completion();
    go(doc, view);
    true
}

/// Ends the session when the caret left the snippet.
pub fn check(doc: &Document, view: &mut ViewState) {
    let session = &mut view.snippets.session;
    if session.as_mut().is_some_and(|s| !s.follow(doc)) {
        *session = None;
    }
}

/// Puts a snippet in place of `start..end` and goes to its first place.
/// Undo takes it back in one step.
pub fn insert(
    doc: &mut Document,
    view: &mut ViewState,
    (start, end): (usize, usize),
    template: &Template,
    indent: Indent,
) {
    let line = doc.line_text(doc.line_of(start));
    let column = start - doc.line_start(doc.line_of(start));
    let leading = line.chars().take(column);
    let leading: String = leading.take_while(|c| matches!(c, ' ' | '\t')).collect();
    let spaces = " ".repeat(indent.size.max(1));
    let selected = match (doc.sel.start(), doc.sel.end()) == (start, end) {
        true => doc.selected_text(),
        false => String::new(),
    };
    let variable = |name: &str| variable(doc, name, start, &selected);
    let r = template.render(&Style {
        eol: doc.eol.as_str(),
        indent: &leading,
        tab: if indent.spaces { &spaces } else { "\t" },
        variable: &variable,
    });
    let mut order: Vec<u32> = r.stops.iter().map(|s| s.number).collect();
    order.sort_by_key(|n| n.checked_sub(1).unwrap_or(u32::MAX));
    order.dedup();
    let mut stops = r.stops;
    if !order.contains(&0) {
        // the end is the last place when no other is
        order.push(0);
        stops.push(Stop {
            start: r.text.len(),
            end: r.text.len(),
            ..Default::default()
        });
    }
    let base = doc.char_to_offset(start.min(end));
    for s in &mut stops {
        s.start += base;
        s.end += base;
    }
    doc.begin_undo_group();
    doc.clear_extra_selections();
    doc.replace_range(start, end, &r.text);
    view.lsp.close_completion();
    view.pairs.clear();
    view.snippets.session = Some(Session {
        at: doc.text_state(),
        stops: stops.into_iter().map(Some).collect(),
        order,
        current: 0,
    });
    go(doc, view);
    doc.end_undo_group();
}

/// The value of a variable of VS Code's snippets; none for other names.
fn variable(doc: &Document, name: &str, at: usize, selected: &str) -> Option<String> {
    use crate::todo::date;
    let path = doc.path.as_deref();
    let line = doc.line_of(at);
    let text = |p: Option<std::borrow::Cow<str>>| p.unwrap_or_default().into_owned();
    if let Some(what) = name.strip_prefix("CURRENT_") {
        let now = crate::platform::clock_secs();
        let (day, second) = (now.div_euclid(86_400), now.rem_euclid(86_400));
        let (y, m, d) = date::civil(day);
        let month = date::MONTHS[m as usize - 1];
        let weekday = date::WEEKDAYS[date::weekday(day)];
        return Some(match what {
            "YEAR" => format!("{y:04}"),
            "YEAR_SHORT" => format!("{:02}", y.rem_euclid(100)),
            "MONTH" => format!("{m:02}"),
            "MONTH_NAME" => month.into(),
            "MONTH_NAME_SHORT" => month[..3].into(),
            "DATE" => format!("{d:02}"),
            "DAY_NAME" => weekday.into(),
            "DAY_NAME_SHORT" => weekday[..3].into(),
            "HOUR" => format!("{:02}", second / 3600),
            "MINUTE" => format!("{:02}", second / 60 % 60),
            "SECOND" => format!("{:02}", second % 60),
            "SECONDS_UNIX" => (crate::session::now_ms() / 1000).to_string(),
            _ => return None,
        });
    }
    let random = || u64::from_str_radix(&crate::session::new_id(), 16).unwrap_or_default();
    Some(match name {
        "TM_SELECTED_TEXT" => selected.into(),
        "TM_CURRENT_LINE" => doc.line_text(line),
        "TM_CURRENT_WORD" => {
            let (a, b) = doc.word_at(at);
            doc.slice(a, b)
        }
        "TM_LINE_INDEX" => line.to_string(),
        "TM_LINE_NUMBER" => (line + 1).to_string(),
        "TM_FILENAME" => text(
            path.and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy()),
        ),
        "TM_FILENAME_BASE" => text(
            path.and_then(|p| p.file_stem())
                .map(|n| n.to_string_lossy()),
        ),
        "TM_DIRECTORY" => text(path.and_then(|p| p.parent()).map(|n| n.to_string_lossy())),
        "TM_FILEPATH" => text(path.map(|n| n.to_string_lossy())),
        "CLIPBOARD" => crate::platform::clipboard_text().unwrap_or_default(),
        "RANDOM" => format!("{:06}", random() % 1_000_000),
        "RANDOM_HEX" => format!("{:06x}", random() & 0xff_ffff),
        "UUID" => {
            let (a, b) = (random(), random());
            let (b, version) = (b >> 2 | 1 << 63, a & 0xfff | 0x4000);
            format!(
                "{:08x}-{:04x}-{version:04x}-{:04x}-{:012x}",
                a >> 32,
                a >> 16 & 0xffff,
                b >> 48,
                b & 0xffff_ffff_ffff
            )
        }
        _ => return None,
    })
}

/// Marks the places that are still to be filled in.
#[allow(clippy::too_many_arguments)]
pub fn paint(
    painter: &egui::Painter,
    doc: &Document,
    lay: &crate::wrap::Layout,
    view: &ViewState,
    tab: usize,
    rows: Range<usize>,
    x_at: impl Fn(usize, usize) -> f32,
    row_top: impl Fn(usize) -> f32,
    colour: egui::Color32,
    elsewhere: impl Fn((usize, usize)) -> Option<Vec<(f32, f32, f32)>>,
) {
    // not between a change from elsewhere and the next key
    let session = view.snippets.session.as_ref();
    let Some(session) = session.filter(|s| doc.is_state(&s.at)) else {
        return;
    };
    let number = session.number();
    for s in session.stops.iter().flatten() {
        let range = (doc.offset_to_char(s.start), doc.offset_to_char(s.end));
        let strength = if s.number == number { 0.9 } else { 0.45 };
        let stroke = egui::Stroke::new(1.0, colour.gamma_multiply(strength));
        if let Some(at) = elsewhere(range) {
            // (left, right and bottom of what is not on the grid of the rows)
            let height = row_top(1) - row_top(0);
            for (x0, x1, bottom) in at {
                let y = egui::Rangef::new(bottom - height + 1.0, bottom - 1.0);
                if range.0 == range.1 {
                    painter.vline(x0, y.shrink(1.0), stroke);
                } else {
                    let r = egui::Rect::from_x_y_ranges(x0..=x1, y);
                    painter.rect_stroke(r, 2.0, stroke, egui::StrokeKind::Outside);
                }
            }
            continue;
        }
        if range.0 == range.1 {
            let (row, col) = lay.locate(doc, range.0, tab);
            if rows.contains(&row) {
                let y = row_top(row) + 2.0..=row_top(row + 1) - 2.0;
                painter.vline(x_at(row, col), y, stroke);
            }
            continue;
        }
        for (row, from, to) in crate::lsp_ui::row_spans(doc, lay, range, tab, rows.clone()) {
            let r = egui::Rect::from_x_y_ranges(
                x_at(row, from)..=x_at(row, to),
                row_top(row) + 1.0..=row_top(row + 1) - 1.0,
            );
            painter.rect_stroke(r, 2.0, stroke, egui::StrokeKind::Outside);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct T(Document, ViewState);

    impl T {
        fn new(text: &str, body: &str) -> T {
            let mut doc = Document::from_bytes(text.as_bytes());
            // (that of a new document is the system's)
            doc.eol = nex_core::Eol::Unix;
            let end = doc.len_chars();
            doc.set_caret(end, false);
            let mut view = ViewState::default();
            let indent = Indent {
                size: 2,
                spaces: true,
                ..Default::default()
            };
            insert(
                &mut doc,
                &mut view,
                (end, end),
                &Template::parse(body),
                indent,
            );
            T(doc, view)
        }

        fn typed(&mut self, text: &str) -> &mut T {
            self.0.for_each_selection(|d| d.type_text(text));
            self
        }

        fn tab(&mut self) -> &mut T {
            assert!(jump(&mut self.0, &mut self.1, false));
            self
        }

        fn back(&mut self) -> &mut T {
            assert!(jump(&mut self.0, &mut self.1, true));
            self
        }

        fn over(&mut self) -> bool {
            check(&self.0, &mut self.1);
            self.1.snippets.session.is_none()
        }

        /// The text with the selections in brackets.
        fn shown(&self) -> String {
            let mut t: Vec<String> = self.0.text().chars().map(String::from).collect();
            t.push(String::new());
            for s in self.0.selections_in_order() {
                t[s.start()].insert(0, '[');
                match s.is_empty() {
                    true => t[s.start()].insert(1, ']'),
                    false => t[s.end() - 1].push(']'),
                }
            }
            t.concat()
        }
    }

    #[test]
    fn through_the_places() {
        let mut t = T::new("  ", "fn ${1:name}($2) {\n\t$0\n}");
        assert_eq!(t.shown(), "  fn [name]() {\n    \n  }");
        t.typed("m").typed("ain").tab();
        assert_eq!(t.shown(), "  fn main([]) {\n    \n  }");
        t.typed("x").back();
        assert_eq!(t.shown(), "  fn [main](x) {\n    \n  }");
        t.typed("é").tab();
        assert_eq!(t.shown(), "  fn é([x]) {\n    \n  }");
        t.tab();
        assert_eq!(t.shown(), "  fn é(x) {\n    []\n  }");
        assert!(t.over());
        assert!(!jump(&mut t.0, &mut t.1, false));
    }

    #[test]
    fn repeated_places() {
        let mut t = T::new("", "for ${1:i} in $1..$2; $1");
        assert_eq!(t.shown(), "for [i] in [i]..; [i]");
        t.typed("no").tab();
        assert_eq!(t.shown(), "for no in no..[]; no");
        t.typed("9").tab();
        assert_eq!(t.shown(), "for no in no..9; no[]");
    }

    #[test]
    fn places_beside_and_in_each_other() {
        let mut t = T::new("", "$1$2$3.");
        t.typed("ab").tab().typed("c").tab().typed("d");
        t.back();
        assert_eq!(t.shown(), "ab[c]d.");
        t.back().typed("x").tab();
        assert_eq!(t.shown(), "x[c]d.");
        let mut t = T::new("", "${1:a ${2:b} c} $0");
        t.tab().typed("xy").back();
        assert_eq!(t.shown(), "[a xy c] ");
        // written over: the one in it is gone
        t.typed("z").tab();
        assert_eq!(t.shown(), "z []");
    }

    #[test]
    fn when_it_ends() {
        let mut t = T::new("one ", "($1, $2)");
        assert!(!t.over());
        t.0.set_caret(0, false);
        assert!(t.over());
        // into another place
        let mut t = T::new("", "(${1:a}, ${2:b}, ${3:c})");
        t.0.set_caret(5, false);
        assert_eq!(t.tab().shown(), "(a, b, [c])");
        // undone
        let mut t = T::new("one ", "(${1:a}, $2)");
        t.0.undo();
        assert_eq!(t.0.text(), "one ");
        assert!(t.over());
        // an edit elsewhere moves it
        let mut t = T::new("one ", "(${1:a}, $2)");
        t.0.replace_range(0, 3, "three");
        t.0.set_caret(8, false);
        assert_eq!(t.tab().shown(), "three (a, [])");
        // no place at all, or only the last
        assert!(T::new("", "plain").over());
        let mut t = T::new("", "f($0)");
        assert!(t.over());
        assert_eq!(t.shown(), "f([])");
    }

    #[test]
    fn choices() {
        let t = T::new("", "${1|let,const|} x");
        assert_eq!(t.shown(), "[let] x");
        assert!(t.1.snippets.choosing);
        assert_eq!(t.1.lsp.completion.as_ref().unwrap().entries.len(), 2);
    }

    #[test]
    fn values() {
        let mut doc = Document::from_bytes(b"say hello");
        doc.path = Some("/x/note.md".into());
        let v = |n: &str| variable(&doc, n, 6, "sel");
        assert_eq!(v("TM_FILENAME_BASE").unwrap(), "note");
        assert_eq!(v("TM_SELECTED_TEXT").unwrap(), "sel");
        assert_eq!(v("TM_CURRENT_WORD").unwrap(), "hello");
        assert_eq!(v("CURRENT_YEAR").unwrap().len(), 4);
        assert_eq!(v("RANDOM").unwrap().len(), 6);
        let uuid = v("UUID").unwrap();
        assert_eq!((uuid.len(), &uuid[14..15]), (36, "4"));
        assert_eq!(v("this"), None);
        assert_eq!(v("CURRENT_MOOD"), None);
    }
}
