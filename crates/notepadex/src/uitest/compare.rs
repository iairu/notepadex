//! View > Compare: both sides are editors.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::compare::*;
use crate::resources::cmd::*;
use egui::{pos2, Key, Modifiers, Pos2};
use std::path::PathBuf;

/// Ctrl, as egui reports it: "command" on every system but macOS.
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

/// A place right of the text on a row of a side (rows from the top of it).
fn point(ui: &mut Ui, left: bool, row: usize) -> Pos2 {
    let app = ui.app();
    let side = if left { Side::Other } else { Side::Document };
    let area = side_of(app, app.active, side).unwrap().1.screen_rect;
    let font = app.settings.font_style.font(app.settings.font_size, false);
    let row_h = ui.h.ctx.fonts_mut(|f| f.row_height(&font)).ceil();
    let area = area.unwrap();
    pos2(area.center().x, area.top() + (row as f32 + 0.5) * row_h)
}

fn files(old: &str, new: &str) -> [PathBuf; 2] {
    let dir = work_dir();
    let paths = [dir.join("old.rs"), dir.join("new.rs")];
    std::fs::write(&paths[0], old).unwrap();
    std::fs::write(&paths[1], new).unwrap();
    paths
}

/// `new.rs` compared with `old.rs`, both open or only the first.
fn compared(old: &str, new: &str, both: bool) -> (Ui, [PathBuf; 2]) {
    let paths = files(old, new);
    let open = if both { &paths[..] } else { &paths[1..] };
    let mut ui = Ui::sized(false, open, egui::vec2(1400.0, 800.0));
    let ctx = ui.h.ctx.clone();
    if both {
        ui.app().activate(1);
        ui.app().run_command(&ctx, CMD_COMPARE_DOC);
    } else {
        compare_with_file(ui.app(), paths[0].clone());
    }
    ui.settle();
    (ui, paths)
}

fn text_of(ui: &mut Ui, name: &str) -> Option<String> {
    let tabs = &ui.app().tabs;
    tabs.iter().find(|t| t.name() == name).map(|t| t.doc.text())
}

fn says(ui: &Ui, text: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

#[test]
fn typing_in_both_sides_of_open_documents() {
    isolated("compare::typing_in_both_sides_of_open_documents", || {
        let (mut ui, paths) = compared("one\ntwo\nthree\n", "one\nTWO\nthree\n", true);
        assert!(says(&ui, "1 of 1 change"));
        // the document's side has the keyboard at first
        ui.key(CTRL, Key::End);
        ui.type_text("four");
        assert_eq!(ui.text(), "one\nTWO\nthree\nfour");
        assert_eq!(text_of(&mut ui, "old.rs").unwrap(), "one\ntwo\nthree\n");
        assert!(says(&ui, "2 changes"));
        // then the other, by a click at the end of its second line
        let p = point(&mut ui, true, 1);
        ui.click_at(p);
        ui.type_text("!");
        assert_eq!(text_of(&mut ui, "old.rs").unwrap(), "one\ntwo!\nthree\n");
        assert_eq!(ui.text(), "one\nTWO\nthree\nfour");
        // Undo, Redo and Save go to it too, and leave the document alone
        ui.key(CTRL, Key::Z);
        assert_eq!(text_of(&mut ui, "old.rs").unwrap(), "one\ntwo\nthree\n");
        ui.key(CTRL, Key::Y);
        ui.key(CTRL, Key::S);
        let saved = |i: usize| std::fs::read_to_string(&paths[i]).unwrap();
        assert_eq!(saved(0), "one\ntwo!\nthree\n");
        assert_eq!(saved(1), "one\nTWO\nthree\n");
        assert_eq!(ui.app().tab().name(), "new.rs");
        // the clipboard, from one side to the other
        ui.key(CTRL, Key::A);
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, IDM_EDIT_COPY);
        ui.settle();
        assert_eq!(ui.clipboard, "one\ntwo!\nthree\n");
        let p = point(&mut ui, false, 0);
        ui.click_at(p);
        ui.key(CTRL, Key::S);
        assert_eq!(saved(1), "one\nTWO\nthree\nfour");
        // the comparison is still there; Esc ends it
        assert!(of(ui.app(), 1).is_some());
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(of(ui.app(), 1).is_none());
        ui.type_text("x");
        assert_eq!(ui.text(), "onex\nTWO\nthree\nfour");
    });
}

/// A file that is not open opens behind the comparison when it is typed in;
/// a side that cannot be written to stays as it is.
#[test]
fn typing_in_a_file_that_is_not_open() {
    isolated("compare::typing_in_a_file_that_is_not_open", || {
        let (mut ui, paths) = compared("one\ntwo\n", "one\n2\n", false);
        assert_eq!(ui.app().tabs.len(), 1);
        let p = point(&mut ui, true, 0);
        ui.click_at(p);
        assert_eq!(ui.app().tabs.len(), 1);
        for t in ["a", "b", "c"] {
            ui.type_text(t);
        }
        assert_eq!(text_of(&mut ui, "old.rs").unwrap(), "oneabc\ntwo\n");
        assert_eq!(ui.app().tab().name(), "new.rs");
        assert_eq!(ui.text(), "one\n2\n");
        ui.key(CTRL, Key::S);
        assert_eq!(std::fs::read_to_string(&paths[0]).unwrap(), "oneabc\ntwo\n");

        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, CMD_COMPARE_SAVED);
        ui.settle();
        let p = point(&mut ui, true, 0);
        ui.click_at(p);
        ui.type_text("no");
        ui.app().run_command(&ctx, IDM_EDIT_DELETE);
        ui.app().run_command(&ctx, IDM_EDIT_LINE_UP);
        ui.settle();
        assert_eq!(of(ui.app(), 0).unwrap().other, "one\n2\n");
        assert_eq!(ui.text(), "one\n2\n");
        assert!(says(&ui, "No differences"));
    });
}

/// The sides scroll together, whichever is scrolled, and Next Change takes
/// the caret along.
#[test]
fn the_sides_scroll_together() {
    isolated("compare::the_sides_scroll_together", || {
        let line = |i: usize| format!("line {i} of the text\n");
        let old: String = (0..300).map(line).collect();
        let new = format!(
            "at the top\nof the file\n{}",
            old.replace("line 200 ", "line two hundred ")
        );
        let (mut ui, _) = compared(&old, &new, true);
        let tops = |ui: &mut Ui| {
            let app = ui.app();
            let other = side_of(app, 1, Side::Other).unwrap().1.scroll_top;
            (other, app.tabs[1].view.scroll_top)
        };
        assert_eq!(tops(&mut ui), (0.0, 0.0));
        for left in [true, false] {
            let p = point(&mut ui, left, 5);
            let before = tops(&mut ui).0;
            ui.hover(p);
            ui.wheel(-400.0);
            let (a, b) = tops(&mut ui);
            assert!(a > before + 100.0 && (a - b).abs() < 0.5, "{a} {b}");
        }
        ui.key(Modifiers::ALT, Key::ArrowDown);
        ui.key(Modifiers::ALT, Key::ArrowDown);
        ui.key(Modifiers::ALT, Key::ArrowDown);
        let (a, b) = tops(&mut ui);
        assert!((a - b).abs() < 0.5, "{a} {b}");
        ui.type_text("X");
        let changed = ui.text().lines().position(|l| l.starts_with('X'));
        assert_eq!(changed, Some(202));
    });
}
