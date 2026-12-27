//! View > Word wrap in a document that is too long to be wrapped while the
//! window waits (crate::wrap): the text on screen is right from the first
//! frame on, and does not move when the background is done.

use super::driver::Ui;
use egui::{pos2, vec2, Event, Key, Modifiers, PointerButton};

const LINES: usize = 40_000;

fn open() -> Ui {
    let words = "the quick brown fox jumps over the lazy dog, again and again ";
    let text: String = (0..LINES)
        .map(|n| format!("{n:07} {}\n", words.repeat(1 + n % 7)))
        .collect();
    let file = super::work_dir().join("long.txt");
    std::fs::write(&file, text).unwrap();
    let mut ui = Ui::paced(false, &[file], vec2(1100.0, 800.0), 1.0 / 60.0);
    ui.settle();
    ui
}

fn guessed(ui: &mut Ui) -> bool {
    let view = &ui.app().tabs[0].view;
    view.layout.as_ref().is_some_and(|(_, l)| l.is_guessed())
}

fn wrap(ui: &mut Ui, on: bool) {
    ui.app().settings.word_wrap = on;
    ui.frame();
    assert_eq!(guessed(ui), on, "it is long enough to wait for");
}

/// Frames until the background is done. In each, `each` is told the first
/// line on screen, and all that is on screen is wrapped as it will be.
fn wait(ui: &mut Ui, mut each: impl FnMut(&mut Ui, usize)) {
    let began = std::time::Instant::now();
    let mut more = 5;
    while more > 0 {
        assert!(began.elapsed().as_secs() < 60, "it is never done");
        ui.frame();
        let view = &ui.app().tabs[0].view;
        let (a, b) = view.visible_lines;
        let guesses = view.layout.as_ref().unwrap().1.guesses(a, b);
        assert!(!guesses, "lines {a} to {b} are a guess");
        each(ui, a);
        more -= usize::from(!guessed(ui));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// How many rows below the first one on screen the caret is.
fn caret_row(ui: &mut Ui) -> f32 {
    let tab = &ui.app().tabs[0];
    let lay = &tab.view.layout.as_ref().unwrap().1;
    let (row, _) = lay.locate(&tab.doc, tab.doc.sel.caret, 4);
    row as f32 - tab.view.scroll_top / tab.view.note_room.row_h
}

#[test]
fn the_text_on_screen_stays() {
    super::isolated("word_wrap::the_text_on_screen_stays", || {
        let mut ui = open();
        let line = LINES / 2;
        ui.app().tabs[0].view.scroll_to_line = Some(line);
        ui.settle();
        let seen = |ui: &mut Ui| ui.app().tabs[0].view.visible_lines.0;
        assert_eq!(seen(&mut ui), line);
        // while the button is held nothing moves under the pointer
        let at = pos2(500.0, 400.0);
        let button = |ui: &mut Ui, pressed| {
            ui.h.event(Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            ui.frame();
        };
        ui.app().tabs[0].view.scroll_to_line = Some(line);
        wrap(&mut ui, true);
        let mut lines = Vec::new();
        wait(&mut ui, |_, top| lines.push(top));
        lines.dedup();
        assert_eq!(lines, [line], "the text moved");

        // another width
        wrap(&mut ui, false);
        ui.app().tabs[0].view.scroll_to_line = Some(line);
        ui.settle();
        ui.h.event(Event::PointerMoved(at));
        button(&mut ui, true);
        wrap(&mut ui, true);
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            ui.frame();
        }
        assert!(guessed(&mut ui), "the rows changed under the pointer");
        button(&mut ui, false);
        wait(&mut ui, |_, _| {});
    });
}

#[test]
fn keys_find_their_way_meanwhile() {
    super::isolated("word_wrap::keys_find_their_way_meanwhile", || {
        let mut ui = open();
        ui.click_at(pos2(500.0, 400.0));
        for key in [Key::End, Key::Home] {
            wrap(&mut ui, false);
            ui.settle();
            wrap(&mut ui, true);
            ui.h.key_press_modifiers(Modifiers::CTRL, key);
            ui.frame();
            wait(&mut ui, |ui, _| {
                let row = caret_row(ui);
                assert!(
                    (-0.1..60.0).contains(&row),
                    "{key:?}: the caret is at {row}"
                );
            });
        }
        // down and up again, a page at a time and by rows
        wrap(&mut ui, false);
        ui.app().tabs[0].doc.set_caret(0, false);
        ui.settle();
        wrap(&mut ui, true);
        for key in [Key::PageDown, Key::ArrowDown, Key::ArrowUp, Key::PageUp] {
            for _ in 0..12 {
                ui.h.key_press_modifiers(Modifiers::NONE, key);
                ui.frame();
                let row = caret_row(&mut ui);
                assert!(
                    (-1.1..60.0).contains(&row),
                    "{key:?}: the caret is at {row}"
                );
            }
        }
        assert_eq!(ui.app().tabs[0].doc.sel.caret, 0);

        // what is typed in the meantime is there, and wrapped
        wrap(&mut ui, false);
        wrap(&mut ui, true);
        ui.h.event(Event::Text("typed ".into()));
        wait(&mut ui, |_, _| {});
        let tab = &ui.app().tabs[0];
        assert!(tab.doc.line_text(0).starts_with("typed 0000000"));
        let lay = tab.view.layout.as_ref().unwrap().1.clone();
        let rows = lay.rows();
        assert!(rows > 2 * LINES, "{rows} rows");
        // a fold or the like leaves the lines as they are: nothing waits
        ui.app().tabs[0].doc.hide_lines(5, 9);
        ui.frame();
        assert!(!guessed(&mut ui));
        let lay = ui.app().tabs[0].view.layout.as_ref().unwrap().1.clone();
        assert_eq!(lay.row_count(7), 0);
        assert!(lay.rows() < rows);
    });
}
