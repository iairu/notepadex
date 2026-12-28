//! "Highlight all matches" of Find and Replace, and the inline Find bar
//! (crate::inline_find).

use super::driver::Ui;
use super::{isolated, work_dir, Problems};
use crate::editor::{FOUND_STYLE, SCOPE_STYLE};
use crate::resources::cmd::{IDM_SEARCH_FIND, IDM_SEARCH_REPLACE};
use egui::{vec2, Key, Modifiers, Role};

const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};
const NONE: Modifiers = Modifiers::NONE;
const ALT: Modifiers = Modifiers::ALT;

fn open(dark: bool, text: &str) -> Ui {
    let file = work_dir().join("text.txt");
    std::fs::write(&file, text).unwrap();
    Ui::sized(dark, &[file], vec2(1200.0, 800.0))
}

fn inline(ui: &mut Ui, on: bool) {
    let page = ui.app().dialogs.preference_page_mut("Searching");
    page.set_checked("IDC_CHECK_INLINEFIND", on);
}

fn run(ui: &mut Ui, command: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, command);
    ui.settle();
}

fn marked(ui: &mut Ui, style: u8) -> Vec<(usize, usize)> {
    let marks = &ui.app().tab().view.extra_marks;
    let of = marks.iter().filter(|m| m.0 == style);
    of.map(|m| (m.1, m.2)).collect()
}

fn sel(ui: &mut Ui) -> (usize, usize) {
    let s = ui.app().doc().sel;
    (s.start(), s.end())
}

fn is_open(ui: &mut Ui) -> bool {
    ui.app().find_results.inline.is_some()
}

/// The text of the bar that counts the matches.
fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen().iter().any(|s| s.label == text || s.value == text)
}

fn click(ui: &mut Ui, name: &str) {
    let seen = ui.seen();
    // (the toolbar has a Replace too: the bar is drawn last)
    let button = seen
        .iter()
        .rev()
        .find(|s| s.role == Role::Button && s.label == name);
    let at = button.unwrap_or_else(|| panic!("no {name}")).rect.center();
    ui.click_at(at);
    ui.settle();
}

/// The dialog highlights while it shows Find or Replace, with its box on.
#[test]
fn the_dialog_highlights_all_matches() {
    isolated("inline_find::the_dialog_highlights_all_matches", || {
        let mut ui = open(false, "one two\nOne three\nnone\n");
        for command in [IDM_SEARCH_FIND, IDM_SEARCH_REPLACE] {
            run(&mut ui, command);
            assert!(ui.app().dialogs.find_open);
            ui.app().dialogs.find.set_text("IDFINDWHAT", "one");
            ui.settle();
            let all = [(0, 3), (8, 11), (19, 22)];
            assert_eq!(marked(&mut ui, FOUND_STYLE), all);
            ui.shot(&format!("dialog-{command}"));
            // as it changes, and what "Match case" leaves
            ui.app().dialogs.find.set_checked("IDMATCHCASE", true);
            ui.settle();
            assert_eq!(marked(&mut ui, FOUND_STYLE), [(0, 3), (19, 22)]);
            ui.app().dialogs.find.set_checked("IDMATCHCASE", false);

            let name = "Highlight all matches";
            let on = |ui: &mut Ui| crate::inline_find::highlights_all(ui.app());
            let toggle = |ui: &mut Ui| {
                let seen = ui.seen();
                let it = seen.iter().find(|s| s.label == name).expect("no box");
                ui.click_at(it.rect.left_center() + vec2(8.0, 0.0));
                ui.settle();
            };
            toggle(&mut ui);
            assert!(!on(&mut ui));
            assert!(marked(&mut ui, FOUND_STYLE).is_empty());
            toggle(&mut ui);
            assert!(on(&mut ui));
            assert_eq!(marked(&mut ui, FOUND_STYLE), all);
            // the other tabs do not, nor does the closed dialog
            ui.app().dialogs.find_tab = 2;
            ui.settle();
            assert!(marked(&mut ui, FOUND_STYLE).is_empty());
            ui.app().dialogs.find_open = false;
            ui.app().dialogs.find_tab = 0;
            ui.settle();
            assert!(marked(&mut ui, FOUND_STYLE).is_empty());
        }
    });
}

/// Enter goes forwards and Ctrl+Enter backwards, again and again; with
/// "Backward direction" it is the other way round.
#[test]
fn enter_and_ctrl_enter_in_the_dialog() {
    isolated("inline_find::enter_and_ctrl_enter_in_the_dialog", || {
        let text = "one two\nOne three\nnone\n";
        let mut ui = open(false, text);
        for command in [IDM_SEARCH_FIND, IDM_SEARCH_REPLACE] {
            let find = &mut ui.app().dialogs.find;
            find.set_checked("IDC_BACKWARDDIRECTION", false);
            ui.app().doc().set_caret(0, false);
            run(&mut ui, command);
            ui.key(CTRL, Key::A);
            ui.type_text("one");
            super::take_ran();
            let go = |ui: &mut Ui, m: Modifiers| {
                ui.key(m, Key::Enter);
                ui.settle();
                sel(ui).0
            };
            let there = [NONE, NONE, NONE, CTRL, CTRL, NONE, CTRL, CTRL];
            let at = there.map(|m| go(&mut ui, m));
            assert_eq!(at, [0, 8, 19, 8, 0, 8, 0, 19]);
            let find = &mut ui.app().dialogs.find;
            find.set_checked("IDC_BACKWARDDIRECTION", true);
            assert_eq!([NONE, CTRL].map(|m| go(&mut ui, m)), [8, 19]);
            // no command of the menus ran, and the text is as it was
            assert!(super::take_ran().is_empty());
            assert_eq!(ui.text(), text);
            assert_eq!(ui.app().dialogs.find.text("IDFINDWHAT"), "one");
            ui.key(NONE, Key::Escape);
        }
    });
}

#[test]
fn finds_while_typing() {
    isolated("inline_find::finds_while_typing", || {
        for dark in [false, true] {
            let mut ui = open(dark, "one two\nOne three\nnone\n");
            inline(&mut ui, true);
            ui.app().doc().set_caret(7, false);
            run(&mut ui, IDM_SEARCH_FIND);
            assert!(is_open(&mut ui) && !ui.app().dialogs.find_open);
            // the word at the caret is there, and typing replaces it
            assert_eq!(ui.app().dialogs.find.text("IDFINDWHAT"), "two");
            ui.type_text("one");
            ui.settle();
            assert_eq!(ui.app().dialogs.find.text("IDFINDWHAT"), "one");
            assert_eq!(sel(&mut ui), (8, 11));
            assert_eq!(marked(&mut ui, FOUND_STYLE), [(0, 3), (8, 11), (19, 22)]);
            assert!(shows(&ui, "2 of 3"));
            ui.shot(&format!("find-dark-{dark}"));

            ui.key(NONE, Key::Enter);
            assert_eq!(sel(&mut ui), (19, 22));
            // around the end, and back
            ui.key(NONE, Key::Enter);
            assert_eq!(sel(&mut ui), (0, 3));
            ui.key(Modifiers::SHIFT, Key::Enter);
            assert_eq!(sel(&mut ui), (19, 22));
            // Ctrl+Enter goes back too
            ui.key(NONE, Key::Enter);
            assert_eq!(sel(&mut ui), (0, 3));
            ui.key(CTRL, Key::Enter);
            assert_eq!(sel(&mut ui), (19, 22));
            click(&mut ui, "Previous Match");
            assert_eq!(sel(&mut ui), (8, 11));
            click(&mut ui, "Next Match");
            assert_eq!(sel(&mut ui), (19, 22));
            // the field still has the keyboard
            ui.key(NONE, Key::Enter);
            assert_eq!(sel(&mut ui), (0, 3));
            ui.key(Modifiers::SHIFT, Key::Enter);
            assert_eq!(sel(&mut ui), (19, 22));

            // the ways to search
            run(&mut ui, IDM_SEARCH_FIND);
            ui.key(ALT, Key::W);
            assert!(shows(&ui, "1 of 2"), "whole words");
            ui.key(ALT, Key::C);
            assert!(shows(&ui, "1 of 1"), "case");
            ui.key(ALT, Key::W);
            ui.key(ALT, Key::C);
            ui.key(ALT, Key::R);
            run(&mut ui, IDM_SEARCH_FIND);
            ui.key(CTRL, Key::A);
            ui.type_text("^o");
            ui.settle();
            assert!(shows(&ui, "1 of 2"), "expression");
            ui.type_text("(");
            ui.settle();
            assert!(shows(&ui, "Not valid"));
            ui.shot(&format!("broken-dark-{dark}"));
            ui.key(ALT, Key::R);
            assert!(shows(&ui, "No results"));
            assert_eq!(ui.text(), "one two\nOne three\nnone\n");

            ui.key(NONE, Key::Escape);
            assert!(!is_open(&mut ui));
            assert!(marked(&mut ui, FOUND_STYLE).is_empty());
            // the editor has the keyboard again
            ui.app().doc().set_caret(0, false);
            ui.type_text("x");
            assert!(ui.text().starts_with("xone"));
        }
    });
}

#[test]
fn replaces() {
    isolated("inline_find::replaces", || {
        let mut ui = open(false, "cat cat\ncat dog\ncat\n");
        inline(&mut ui, true);
        run(&mut ui, IDM_SEARCH_REPLACE);
        ui.type_text("cat");
        ui.settle();
        ui.key(NONE, Key::Tab);
        // past the buttons in the field
        let field = ui
            .seen()
            .into_iter()
            .find(|s| s.role == Role::TextInput && s.label == "Replace")
            .expect("no field");
        ui.click_at(field.rect.center());
        ui.type_text("bird");
        ui.settle();
        assert_eq!(ui.app().dialogs.find.text("IDREPLACEWITH"), "bird");
        ui.shot("replace");
        ui.key(NONE, Key::Enter);
        assert_eq!(ui.text(), "bird cat\ncat dog\ncat\n");
        assert_eq!(sel(&mut ui), (5, 8));
        click(&mut ui, "Replace");
        assert_eq!(ui.text(), "bird bird\ncat dog\ncat\n");
        click(&mut ui, "Replace All");
        assert_eq!(ui.text(), "bird bird\nbird dog\nbird\n");
        // one step back
        let ctx = ui.h.ctx.clone();
        ui.app()
            .run_command(&ctx, crate::resources::cmd::IDM_EDIT_UNDO);
        ui.settle();
        assert_eq!(ui.text(), "bird bird\ncat dog\ncat\n");
        click(&mut ui, "Toggle Replace");
        assert!(!ui.seen().iter().any(|s| s.label == "Replace All"));
        click(&mut ui, "Open the Find dialog");
        assert!(ui.app().dialogs.find_open && !is_open(&mut ui));
    });
}

/// The part searched stays while the matches in it are gone to, and grows
/// with what is replaced.
#[test]
fn in_the_selection_only() {
    isolated("inline_find::in_the_selection_only", || {
        let mut ui = open(false, "a1 a2\na3 a4\na5 a6\n");
        inline(&mut ui, true);
        run(&mut ui, IDM_SEARCH_REPLACE);
        ui.type_text("a");
        ui.app().dialogs.find.set_text("IDREPLACEWITH", "long");
        // "a2\na3 a" + "4"
        ui.app().doc().select(3, 11);
        ui.settle();
        click(&mut ui, "Find in Selection");
        assert_eq!(marked(&mut ui, SCOPE_STYLE), [(3, 11)]);
        assert_eq!(marked(&mut ui, FOUND_STYLE), [(3, 4), (6, 7), (9, 10)]);
        assert!(shows(&ui, "1 of 3"));
        ui.shot("in-selection");
        let mut at = Vec::new();
        for _ in 0..4 {
            click(&mut ui, "Next Match");
            at.push(sel(&mut ui).0);
        }
        assert_eq!(at, [6, 9, 3, 6]);
        click(&mut ui, "Previous Match");
        click(&mut ui, "Previous Match");
        assert_eq!(sel(&mut ui).0, 9);
        click(&mut ui, "Replace All");
        assert_eq!(ui.text(), "a1 long2\nlong3 long4\na5 a6\n");
        assert_eq!(marked(&mut ui, SCOPE_STYLE), [(3, 20)]);
        assert!(shows(&ui, "No results"));
        click(&mut ui, "Find in Selection");
        assert!(marked(&mut ui, SCOPE_STYLE).is_empty());
        // on from there: that of "a5"
        assert!(shows(&ui, "2 of 3"));
    });
}

/// The match gone to is never under the bar, and the text stays where it is
/// when the bar comes and goes.
#[test]
fn covers_no_match() {
    isolated("inline_find::covers_no_match", || {
        let line = format!("{}needle\n", "x ".repeat(45));
        let mut wrong = Problems::default();
        let mut ui = open(false, &line.repeat(200));
        inline(&mut ui, true);
        for wrap in [false, true] {
            ui.app().settings.word_wrap = wrap;
            for first in [0, 90] {
                let doc = ui.app().doc();
                let at = doc.line_start(first);
                doc.set_caret(at, false);
                ui.app().tab().view.scroll_to_line = Some(first);
                ui.settle();
                let top = |ui: &mut Ui| {
                    let v = &ui.app().tab().view;
                    v.text_area.unwrap().origin.y
                };
                let before = top(&mut ui);
                run(&mut ui, IDM_SEARCH_REPLACE);
                let name = format!("wrap {wrap}, line {first}");
                wrong.check((top(&mut ui) - before).abs() < 1.0, || {
                    format!("{name}: the text moved when it opened")
                });
                ui.type_text("needle");
                ui.settle();
                let tab = ui.app().tab();
                let (view, doc) = (&tab.view, &tab.doc);
                let lay = view.layout.as_ref().unwrap().1.clone();
                let corner = view.screen_rect.unwrap().min.to_vec2();
                let match_at = view.text_area.unwrap().place(&lay, doc, doc.sel.start());
                let match_at = match_at + corner;
                let text = view.text_rect.unwrap();
                let cover = view.find_cover;
                wrong.check(doc.line_of(doc.sel.start()) == first, || {
                    format!("{name}: went to line {}", doc.line_of(doc.sel.start()))
                });
                wrong.check(match_at.x > text.right() - cover.x, || {
                    format!("{name}: the test looks at nothing")
                });
                wrong.check(match_at.y >= text.top() + cover.y - 1.0, || {
                    format!("{name}: under the bar, at {match_at:?} of {text:?}")
                });
                ui.shot(&format!("covers-{wrap}-{first}"));
                ui.key(NONE, Key::Escape);
                ui.settle();
            }
        }
        wrong.finish();
    });
}

/// A long document, whose matches are found on another thread, and lines far
/// from those on screen before.
#[test]
fn far_away() {
    isolated("inline_find::far_away", || {
        let mut text = "some words here\n".repeat(9_000);
        text.push_str("the needle\n");
        let mut ui = open(false, &text);
        inline(&mut ui, true);
        run(&mut ui, IDM_SEARCH_FIND);
        ui.type_text("needle");
        for _ in 0..200 {
            ui.settle();
            if shows(&ui, "1 of 1") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(shows(&ui, "1 of 1"));
        let at = sel(&mut ui);
        assert_eq!(at.1 - at.0, 6);
        assert_eq!(marked(&mut ui, FOUND_STYLE), [at]);
    });
}

/// In a narrow window, as on a phone, the bar fits.
#[test]
fn narrow_and_in_preferences() {
    isolated("inline_find::narrow_and_in_preferences", || {
        let mut ui = open(true, "one two one\n");
        inline(&mut ui, true);
        ui.resize(vec2(400.0, 700.0));
        run(&mut ui, IDM_SEARCH_REPLACE);
        ui.type_text("one");
        ui.settle();
        ui.shot("narrow");
        assert!(shows(&ui, "1 of 2"));
        for s in ui.seen() {
            if ["Toggle Replace", "Next Match", "Replace All"].contains(&s.label.as_str()) {
                assert!(s.rect.left() > 0.0 && s.rect.right() <= 400.0, "{s:?}");
            }
        }
        // turned off in Preferences: gone, and the dialog is back
        inline(&mut ui, false);
        ui.settle();
        assert!(!is_open(&mut ui));
        ui.resize(vec2(1200.0, 800.0));
        run(&mut ui, IDM_SEARCH_FIND);
        assert!(ui.app().dialogs.find_open);
        ui.app().dialogs.find_open = false;
        ui.app().dialogs.set_preferences("open=Searching");
        ui.settle();
        ui.shot("preferences");
    });
}
