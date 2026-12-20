//! Search menu commands beyond Find and Replace: the token styles (Style
//! All Occurrences of Token, Style One Token, Clear Style, Jump Up / Down,
//! Copy Styled Text), Find (Volatile) Next / Previous and Change History.

use crate::app::App;
use crate::resources::cmd::*;
use nex_core::{Document, SearchOptions};

/// Style 0 is the Find dialog's Mark style ("Find Mark Style"); the
/// token styles are 1 to 5.
pub const FIND_MARK_STYLE: u8 = 0;

/// Every match of `needle` in `doc`.
pub fn find_all(doc: &Document, needle: &str, opts: SearchOptions) -> Vec<(usize, usize)> {
    let opts = SearchOptions {
        wrap_around: false,
        backward: false,
        ..opts
    };
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    let mut from = 0;
    while let Some((a, b)) = nex_core::find(doc.rope(), needle, from, &opts) {
        out.push((a, b));
        from = if b > a { b } else { b + 1 };
        if from > doc.len_chars() {
            break;
        }
    }
    out
}

/// The selection, or the word at the caret.
fn selection_or_word(doc: &Document) -> (usize, usize) {
    if doc.sel.is_empty() {
        doc.word_at(doc.sel.caret)
    } else {
        (doc.sel.start(), doc.sel.end())
    }
}

fn style_of(id: i32, base: i32) -> u8 {
    (id - base + 1) as u8
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    match id {
        IDM_SEARCH_MARKALLEXT1..=IDM_SEARCH_UNMARKALLEXT5 | IDM_SEARCH_CLEARALLMARKS => {
            // Notepad++ numbers these in pairs: style, clear style
            if id == IDM_SEARCH_CLEARALLMARKS {
                for s in 1..=5 {
                    app.doc().clear_marks(Some(s));
                }
                return true;
            }
            let style = ((id - IDM_SEARCH_MARKALLEXT1) / 2 + 1) as u8;
            if (id - IDM_SEARCH_MARKALLEXT1) % 2 == 1 {
                app.doc().clear_marks(Some(style));
                return true;
            }
            let page = app.dialogs.preference_page("Highlighting");
            let opts = SearchOptions {
                match_case: page.checked("IDC_CHECK_MARKALLCASESENSITIVE"),
                // on by default in Notepad++
                whole_word: page
                    .checks
                    .get("IDC_CHECK_MARKALLWHOLEWORDONLY")
                    .copied()
                    .unwrap_or(true),
                ..Default::default()
            };
            let doc = app.doc();
            let (a, b) = selection_or_word(doc);
            let needle = doc.slice(a, b);
            if needle.is_empty() {
                return true;
            }
            for (a, b) in find_all(doc, &needle, opts) {
                doc.add_mark(style, a, b);
            }
        }
        IDM_SEARCH_MARKONEEXT1..=IDM_SEARCH_MARKONEEXT5 => {
            let style = style_of(id, IDM_SEARCH_MARKONEEXT1);
            let doc = app.doc();
            let (a, b) = selection_or_word(doc);
            doc.add_mark(style, a, b);
        }
        IDM_SEARCH_GONEXTMARKER1..=IDM_SEARCH_GONEXTMARKER5
        | IDM_SEARCH_GOPREVMARKER1..=IDM_SEARCH_GOPREVMARKER5
        | IDM_SEARCH_GONEXTMARKER_DEF
        | IDM_SEARCH_GOPREVMARKER_DEF => {
            let next = matches!(id, IDM_SEARCH_GONEXTMARKER1..=IDM_SEARCH_GONEXTMARKER5)
                || id == IDM_SEARCH_GONEXTMARKER_DEF;
            let style = match id {
                IDM_SEARCH_GONEXTMARKER_DEF | IDM_SEARCH_GOPREVMARKER_DEF => FIND_MARK_STYLE,
                IDM_SEARCH_GONEXTMARKER1..=IDM_SEARCH_GONEXTMARKER5 => {
                    style_of(id, IDM_SEARCH_GONEXTMARKER1)
                }
                _ => style_of(id, IDM_SEARCH_GOPREVMARKER1),
            };
            let tab = app.tab();
            let marks = tab.doc.marks(style);
            let (sa, sb) = (tab.doc.sel.start(), tab.doc.sel.end());
            // wraps around at the ends, as Notepad++ does
            let target = if next {
                marks
                    .iter()
                    .find(|m| m.0 >= sb && *m != &(sa, sb))
                    .or_else(|| marks.first())
            } else {
                marks
                    .iter()
                    .rev()
                    .find(|m| m.1 <= sa && *m != &(sa, sb))
                    .or_else(|| marks.last())
            };
            if let Some(&(a, b)) = target {
                tab.doc.select(a, b);
                tab.view.reveal_caret = true;
            }
        }
        IDM_SEARCH_STYLE1TOCLIP..=IDM_SEARCH_STYLE5TOCLIP
        | IDM_SEARCH_ALLSTYLESTOCLIP
        | IDM_SEARCH_MARKEDTOCLIP => {
            let doc = &app.tab().doc;
            let ranges: Vec<(usize, usize)> = match id {
                IDM_SEARCH_MARKEDTOCLIP => doc.marks(FIND_MARK_STYLE),
                IDM_SEARCH_ALLSTYLESTOCLIP => {
                    let mut r: Vec<(usize, usize)> = doc
                        .all_marks()
                        .into_iter()
                        .filter(|m| (1..=5).contains(&m.0))
                        .map(|m| (m.1, m.2))
                        .collect();
                    r.sort();
                    // overlapping ranges of different styles count once
                    let mut merged: Vec<(usize, usize)> = Vec::new();
                    for (a, b) in r {
                        match merged.last_mut() {
                            Some(l) if a <= l.1 => l.1 = l.1.max(b),
                            _ => merged.push((a, b)),
                        }
                    }
                    merged
                }
                _ => doc.marks(style_of(id, IDM_SEARCH_STYLE1TOCLIP)),
            };
            let eol = doc.eol.as_str();
            let text: Vec<String> = ranges.iter().map(|(a, b)| doc.slice(*a, *b)).collect();
            if !text.is_empty() {
                ctx.copy_text(text.join(eol));
            }
        }

        // ----- Find (Volatile) ---------------------------------------------
        IDM_SEARCH_VOLATILE_FINDNEXT | IDM_SEARCH_VOLATILE_FINDPREV => {
            let back = id == IDM_SEARCH_VOLATILE_FINDPREV;
            let opts = SearchOptions {
                match_case: app.dialogs.find.checked("IDMATCHCASE"),
                whole_word: app.dialogs.find.checked("IDWHOLEWORD"),
                wrap_around: true,
                backward: back,
            };
            let tab = app.tab();
            let (a, b) = selection_or_word(&tab.doc);
            let needle = tab.doc.slice(a, b);
            if needle.is_empty() || needle.contains(['\n', '\r']) {
                return true;
            }
            let from = if back { a } else { b };
            match nex_core::find(tab.doc.rope(), &needle, from, &opts) {
                Some((a, b)) => {
                    tab.doc.select(a, b);
                    tab.view.reveal_caret = true;
                }
                None => {
                    app.notify(ctx, format!("Find: Can't find the text \"{needle}\""));
                    crate::prefs::beep(app);
                }
            }
        }

        // ----- Change History ----------------------------------------------
        IDM_SEARCH_CHANGED_NEXT | IDM_SEARCH_CHANGED_PREV => {
            let tab = app.tab();
            let changed = tab.doc.changed_lines();
            // the blocks of changed lines: jump to the start of the next one
            let starts: Vec<usize> = changed
                .keys()
                .copied()
                .filter(|l| *l == 0 || !changed.contains_key(&(l - 1)))
                .collect();
            let line = tab.doc.line_of(tab.doc.sel.caret);
            let target = if id == IDM_SEARCH_CHANGED_NEXT {
                starts
                    .iter()
                    .find(|l| **l > line)
                    .or_else(|| starts.first())
            } else {
                // the block the caret is in counts as the current one
                let current = starts.iter().rev().find(|l| **l <= line).copied();
                starts
                    .iter()
                    .rev()
                    .find(|l| Some(**l) != current && **l < line)
                    .or_else(|| starts.last())
            };
            if let Some(&l) = target {
                let pos = tab.doc.line_start(l);
                tab.doc.set_caret(pos, false);
                tab.view.reveal_caret = true;
            } else {
                crate::prefs::beep(app);
            }
        }
        IDM_SEARCH_CLEAR_CHANGE_HISTORY => app.doc().clear_change_history(),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_all() {
        let d = Document::from_bytes(b"ab ab xab");
        let o = SearchOptions {
            whole_word: true,
            ..Default::default()
        };
        assert_eq!(find_all(&d, "ab", o), vec![(0, 2), (3, 5)]);
        assert_eq!(find_all(&d, "ab", SearchOptions::default()).len(), 3);
    }

    #[test]
    fn command_pairs() {
        // style / clear style alternate in Notepad++'s numbering
        assert_eq!(IDM_SEARCH_UNMARKALLEXT1, IDM_SEARCH_MARKALLEXT1 + 1);
        assert_eq!(IDM_SEARCH_MARKALLEXT5, IDM_SEARCH_MARKALLEXT1 + 8);
        assert_eq!(IDM_SEARCH_UNMARKALLEXT5, IDM_SEARCH_MARKALLEXT1 + 9);
        assert_eq!(IDM_SEARCH_CLEARALLMARKS, IDM_SEARCH_UNMARKALLEXT5 + 1);
        assert_eq!(IDM_SEARCH_GONEXTMARKER5, IDM_SEARCH_GONEXTMARKER1 + 4);
        assert_eq!(IDM_SEARCH_GOPREVMARKER5, IDM_SEARCH_GOPREVMARKER1 + 4);
        assert_eq!(IDM_SEARCH_MARKONEEXT5, IDM_SEARCH_MARKONEEXT1 + 4);
        assert_eq!(IDM_SEARCH_STYLE5TOCLIP, IDM_SEARCH_STYLE1TOCLIP + 4);
    }
}
