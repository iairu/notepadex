//! View > Zen Mode and View > Typewriter Mode, alone and together.

use super::driver::Ui;
use crate::panels::Panel;
use crate::zen::{CMD_TYPEWRITER, CMD_ZEN};
use egui::{pos2, vec2, Key, Modifiers, Rect};

fn open() -> Ui {
    let text: String = (1..=300)
        .map(|i| format!("Line {i} of a long letter to a friend.\n"))
        .collect();
    let file = super::work_dir().join("letter.txt");
    std::fs::write(&file, text).unwrap();
    let mut ui = Ui::sized(false, &[file], vec2(1100.0, 800.0));
    ui.settle();
    ui
}

fn run(ui: &mut Ui, id: i32) {
    ui.app().pending_commands.push(id);
    rest(ui);
}

/// Until the scrolling has come to its end.
fn rest(ui: &mut Ui) {
    for _ in 0..12 {
        ui.frame();
    }
}

fn caret(ui: &mut Ui) -> Rect {
    ui.app().tab().view.caret_rect.expect("the caret is drawn")
}

/// How far the caret is from the middle of the editor.
fn off_middle(ui: &mut Ui) -> f32 {
    let area = ui.app().tab().view.screen_rect.unwrap();
    (caret(ui).center().y - area.center().y).abs()
}

/// Whether the caret is in the row in the middle: the text stands on whole
/// rows, so that one can be half a row off.
fn in_middle(ui: &mut Ui) -> bool {
    let row = ui.app().tab().view.note_room.row_h;
    off_middle(ui) < row / 2.0 + 3.0
}

fn go(ui: &mut Ui, line: usize) {
    let doc = &mut ui.app().tab().doc;
    doc.set_caret(doc.line_start(line), false);
    ui.app().tab().view.reveal_caret = true;
    rest(ui);
}

fn full_screen(ui: &Ui) -> Option<bool> {
    let last = ui.window.iter().rev().find(|w| w.starts_with("Fullscreen"));
    last.map(|w| w == "Fullscreen(true)")
}

/// The command palette opens below the title bar, and these have none.
#[test]
fn the_palette_without_a_title_bar() {
    use crate::resources::cmd::{IDM_VIEW_DISTRACTIONFREE, IDM_VIEW_POSTIT};
    super::isolated("zen::the_palette_without_a_title_bar", || {
        let mut ui = open();
        for mode in [IDM_VIEW_POSTIT, IDM_VIEW_DISTRACTIONFREE] {
            run(&mut ui, mode);
            ui.app().palette.show(">Zen");
            rest(&mut ui);
            let seen = ui.seen().into_iter().find(|s| s.label.contains("Zen Mode"));
            let at = seen.expect("the palette is shown").rect;
            assert!(at.top() < 200.0 && at.left() > 100.0, "{at:?}");
            ui.key(Modifiers::NONE, Key::Escape);
            run(&mut ui, mode);
        }
    });
}

#[test]
fn typewriter() {
    super::isolated("zen::typewriter", || {
        let mut ui = open();
        // off: the caret walks down the window
        assert!(off_middle(&mut ui) > 200.0);
        run(&mut ui, CMD_TYPEWRITER);
        // the first line, the last one and those between
        assert!(in_middle(&mut ui), "first line");
        // and nothing is drawn in the room above the first line
        let area = ui.app().tab().view.screen_rect.unwrap();
        let p = ui.picture();
        let at = |x: f32, y: f32| p.px[y as usize * p.size[0] + x as usize];
        let (x, y) = (area.left() + 300.0, area.top() + 40.0);
        assert!((0..60).all(|i| at(x + i as f32, y + i as f32 / 3.0) == at(x, y)));
        for line in [1, 150, 299, 300, 40] {
            go(&mut ui, line);
            let off = off_middle(&mut ui);
            assert!(in_middle(&mut ui), "line {line}: {off}");
        }
        // new lines and the arrow keys: the text moves, not the caret
        let at = caret(&mut ui).top();
        for _ in 0..3 {
            ui.key(Modifiers::NONE, Key::Enter);
            ui.type_text("typed");
            ui.key(Modifiers::NONE, Key::ArrowDown);
            rest(&mut ui);
            assert!((caret(&mut ui).top() - at).abs() < 1.0);
        }
        ui.shot("typewriter");
        // a click puts the caret in the line under it, which goes to the
        // middle at once
        for y in [250.0, 650.0] {
            let line = line_under(&mut ui, y);
            assert_ne!(line, caret_line(&mut ui));
            ui.click_at(pos2(300.0, y));
            rest(&mut ui);
            assert_eq!(caret_line(&mut ui), line);
            assert!(ui.app().doc().sel.is_empty());
            assert!(in_middle(&mut ui), "clicked at {y}");
        }
        let top = ui.app().tab().view.scroll_top;
        // the wheel scrolls as always
        ui.wheel(-300.0);
        assert!(ui.app().tab().view.scroll_top > top);
        // zoomed and in a lower window, the caret's line stays in the middle
        go(&mut ui, 100);
        ui.app().zoom_by(6.0);
        rest(&mut ui);
        assert!(in_middle(&mut ui));
        ui.app().panels.show(Panel::ClipboardHistory);
        ui.app().find_results.open = true;
        rest(&mut ui);
        assert!(in_middle(&mut ui));
        // off again: the first line is at the top of the window
        run(&mut ui, CMD_TYPEWRITER);
        go(&mut ui, 0);
        assert_eq!(ui.app().tab().view.scroll_top, 0.0);
    });
}

fn caret_line(ui: &mut Ui) -> usize {
    let doc = ui.app().doc();
    doc.line_of(doc.sel.caret)
}

fn line_under(ui: &mut Ui, y: f32) -> usize {
    let (row_h, caret) = (ui.app().tab().view.note_room.row_h, caret(ui));
    let rows = ((y - caret.center().y) / row_h).round();
    (caret_line(ui) as f32 + rows) as usize
}

fn button(ui: &mut Ui, pos: egui::Pos2, pressed: bool) {
    ui.h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    ui.frame();
}

/// The text goes to the middle after the first click: the next ones, and a
/// drag, are about the text that was clicked and not what is there by then.
#[test]
fn typewriter_double_click_and_drag() {
    super::isolated("zen::typewriter_double_click_and_drag", || {
        let text = "Some words in a long letter to a friend.\n".repeat(300);
        let file = super::work_dir().join("letter.txt");
        std::fs::write(&file, text).unwrap();
        let mut ui = Ui::paced(false, &[file], vec2(1100.0, 800.0), 1.0 / 60.0);
        run(&mut ui, CMD_TYPEWRITER);
        let wait = |ui: &mut Ui| (0..60).for_each(|_| ui.frame());
        let selected = |ui: &mut Ui| {
            let doc = ui.app().doc();
            let (a, b) = (doc.sel.start(), doc.sel.end());
            (doc.line_of(a), doc.slice(a, b))
        };
        // frames between the clicks: the text is on its way, or there
        for between in [0, 1, 3, 8, 14] {
            for y in [220.0, 620.0] {
                go(&mut ui, 100);
                wait(&mut ui);
                let at = pos2(300.0, y);
                let line = line_under(&mut ui, y);
                ui.hover(at);
                button(&mut ui, at, true);
                button(&mut ui, at, false);
                let first = ui.app().doc().sel.caret;
                let (a, b) = ui.app().doc().word_at(first);
                let word = ui.app().doc().slice(a, b);
                (0..between).for_each(|_| ui.frame());
                button(&mut ui, at, true);
                let what = format!("{between} frames, {y}");
                assert_eq!(selected(&mut ui), (line, word.clone()), "{what}");
                // held for a while without moving
                (0..40).for_each(|_| ui.frame());
                assert_eq!(selected(&mut ui), (line, word), "{what}, held");
                // two rows down, by words
                let row = ui.app().tab().view.note_room.row_h;
                let to = at + vec2(0.0, 2.0 * row);
                ui.h.event(egui::Event::PointerMoved(to));
                (0..3).for_each(|_| ui.frame());
                assert_eq!(selected(&mut ui).0, line, "{what}, dragged");
                assert_eq!(caret_line(&mut ui), line + 2, "{what}, dragged");
                button(&mut ui, to, false);
                wait(&mut ui);
                assert!(in_middle(&mut ui), "{what}");
            }
        }
        // a third click takes the line of the first
        go(&mut ui, 100);
        wait(&mut ui);
        let at = pos2(300.0, 620.0);
        let line = line_under(&mut ui, at.y);
        ui.hover(at);
        for _ in 0..3 {
            button(&mut ui, at, true);
            button(&mut ui, at, false);
            (0..4).for_each(|_| ui.frame());
        }
        let row = "Some words in a long letter to a friend.\n".to_string();
        assert_eq!(selected(&mut ui), (line, row));
        // the text stays while the pointer selects, and goes to the middle
        // when the button comes up
        go(&mut ui, 100);
        wait(&mut ui);
        let top = ui.app().tab().view.scroll_top;
        let (from, to) = (pos2(300.0, 220.0), pos2(420.0, 300.0));
        let lines = (line_under(&mut ui, from.y), line_under(&mut ui, to.y));
        ui.hover(from);
        button(&mut ui, from, true);
        ui.h.event(egui::Event::PointerMoved(to));
        wait(&mut ui);
        assert_eq!(ui.app().tab().view.scroll_top, top);
        button(&mut ui, to, false);
        wait(&mut ui);
        assert_eq!((selected(&mut ui).0, caret_line(&mut ui)), lines);
        assert!(in_middle(&mut ui));
    });
}

#[test]
fn typewriter_with_wrapped_lines_and_a_long_one() {
    super::isolated("zen::typewriter_with_wrapped_lines_and_a_long_one", || {
        let mut ui = open();
        let long = "word ".repeat(400);
        ui.type_text(&long);
        run(&mut ui, CMD_TYPEWRITER);
        // sideways the caret is brought into view as always
        assert!(in_middle(&mut ui));
        let area = ui.app().tab().view.screen_rect.unwrap();
        assert!(area.x_range().contains(caret(&mut ui).center().x));
        ui.app().settings.word_wrap = true;
        rest(&mut ui);
        // each wrapped row is a row of the typewriter
        for _ in 0..3 {
            ui.key(Modifiers::NONE, Key::ArrowUp);
            rest(&mut ui);
            assert!(in_middle(&mut ui));
        }
    });
}

#[test]
fn zen() {
    super::isolated("zen::zen", || {
        let mut ui = open();
        ui.app().panels.show(Panel::DocumentList);
        ui.settle();
        let before = ui.app().tab().view.screen_rect.unwrap();
        assert!(before.width() < 1000.0);
        run(&mut ui, CMD_ZEN);
        assert_eq!(full_screen(&ui), Some(true));
        // the text has the whole window, without bars or panels
        let area = ui.app().tab().view.screen_rect.unwrap();
        assert_eq!(area.size(), vec2(1100.0, 800.0));
        assert!(ui.app().panels.open.is_empty());
        assert!(caret(&mut ui).left() > 200.0);
        // the way out is shown for a while
        ui.shot("zen-hint");
        for _ in 0..20 {
            ui.frame();
        }
        ui.shot("zen");
        // quitting now keeps the panels for the next start
        let kept = crate::prefs::panels_value(ui.app());
        assert_eq!(kept, Panel::DocumentList.command().to_string());
        // a panel opened meanwhile can be seen
        ui.app().panels.show(Panel::FunctionList);
        ui.settle();
        assert!(ui.app().tab().view.screen_rect.unwrap().width() < 1000.0);
        // Esc alone is not the way out, nor with typing between
        ui.click_at(pos2(500.0, 400.0));
        ui.key(Modifiers::NONE, Key::Escape);
        rest(&mut ui);
        assert!(ui.app().modes.zen);
        // one frame each: a hand is faster than `Ui::key` is here
        for pressed in [true, false, true] {
            ui.h.event(egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
            ui.frame();
        }
        rest(&mut ui);
        assert!(!ui.app().modes.zen);
        assert_eq!(full_screen(&ui), Some(false));
        let open = &ui.app().panels.open;
        assert_eq!(open[..], [Panel::DocumentList, Panel::FunctionList]);
    });
}

#[test]
fn both_together() {
    super::isolated("zen::both_together", || {
        let mut ui = open();
        // by their keys, in the one order and the other
        for typewriter_first in [true, false] {
            let zen = Modifiers::SHIFT;
            let typewriter = Modifiers::CTRL | Modifiers::SHIFT;
            for first in [typewriter_first, !typewriter_first] {
                ui.key(if first { typewriter } else { zen }, Key::F11);
                rest(&mut ui);
            }
            assert!(ui.app().modes.zen && ui.app().settings.typewriter);
            for line in [0, 120, 300] {
                go(&mut ui, line);
                let off = off_middle(&mut ui);
                assert!(in_middle(&mut ui), "line {line}: {off}");
            }
            go(&mut ui, 120);
            for _ in 0..20 {
                ui.frame();
            }
            ui.shot("zen-and-typewriter");
            // each is left alone
            ui.key(zen, Key::F11);
            rest(&mut ui);
            assert!(!ui.app().modes.zen && ui.app().settings.typewriter);
            assert!(in_middle(&mut ui));
            ui.key(typewriter, Key::F11);
            rest(&mut ui);
            assert!(!ui.app().settings.typewriter);
        }
    });
}

#[test]
fn beside_the_modes_of_notepad_plus_plus() {
    use crate::resources::cmd::*;
    super::isolated("zen::beside_the_modes_of_notepad_plus_plus", || {
        let mut ui = open();
        // Distraction Free and Zen Mode take each other's place
        run(&mut ui, IDM_VIEW_DISTRACTIONFREE);
        run(&mut ui, CMD_ZEN);
        let m = ui.app().modes;
        assert!(m.zen && !m.distraction_free);
        run(&mut ui, IDM_VIEW_DISTRACTIONFREE);
        let m = ui.app().modes;
        assert!(!m.zen && m.distraction_free);
        assert_eq!(full_screen(&ui), Some(true));
        run(&mut ui, IDM_VIEW_DISTRACTIONFREE);
        assert_eq!(full_screen(&ui), Some(false));
        // the full screen that was there before stays
        run(&mut ui, IDM_VIEW_FULLSCREENTOGGLE);
        run(&mut ui, CMD_ZEN);
        run(&mut ui, CMD_ZEN);
        assert_eq!(full_screen(&ui), Some(true));
    });
}
